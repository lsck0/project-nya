phase: P0
week: 1 of First four weeks
started: 2026-12-22
timebox_days: 28
designer_days: 0

## Now

Phase P0, timebox 28 days. Weeks 1 to 4 of the first four weeks are on `master`, and parts of P1a, P1b, P2, P3, P5, P6,
P7, P8 and P10 landed ahead of their phases. Seven branches are open since 2027-01-02, see Open branches.

On 2027-01-02 the whole language was swept, each requirement of LANGUAGE_SPEC by small programs, with every entry of
this file and every file of `lib/`. What came of it stands under Where the language stands and in the entries below; the
reports with their programs are in `.git/findings-2027-01-02/`, and those of the review of 2026-12-26 in
`.git/findings-2026-12-26/`, on this machine alone.

The designer's orders in force, in their own words:

- "keep going, land the open branches but dont start new work after this", of 2027-01-02, 05:25: the open branches land,
  and nothing new starts until the designer says so. Then the benchmarks, "once all open work has landed".
- "start impl work. 10 at once", of 2027-01-02, which lifts "dont start any new work" of 2027-01-01 and "dont start that
  work yet" of the same day. What a question at the end of this file asks still waits for its answer.
- "prioritize exactly those gaps.", of 2027-01-02: what keeps `examples/hello_engine` from compiling, `context`, the
  type `Location`, the shapes `Float` and `Vector` and what else its errors come from. It comes before the refactor and
  before the order of the phases, mistakes in `lib/` that it meets included, see Order of work, What `hello_engine`
  waits for.
- The refactor of R-378 comes after them, and features go on beside it: each of its steps reserves its files for at most
  two days, features continue in all others, by the designer, 2026-12-31. "ignore the library so far. We only focus on
  the compiler." Work on `lib/`, the examples, the ports and shaders is listed below and waits.
- "Work ONLY on the compiler", "(that includes compiler tooling ofc)", of 2026-12-30, and "So 10 work trees at once", of
  2026-12-31: up to ten branches, five for bugs and tooling and five for features. "And ideally, before doing anything,
  merge everything, of course."
- Crashes "are unacceptable and they need to be fixed": one is fixed before any other work.
- "Move forward mostly independently, [...] do best effort um, decisions for now." So what is open gets decided.
- "Make sure i can program embedded devices like esp32 with this", of 2026-12-31, "C3", and "Gan we just generally
  target 32bit?" So 32-bit targets in general, `riscv32-none` first; to write a program onto a device is the work of
  other tools. It checks today, and its code generation is P8.
- `README.md` is the designer's own.

What stands on `master`:

- `nya check`, `build`, `run`, `test` with its check that no test that passed fails, `format`, `fix`, `bind`, `query`
  with `type`, `definition`, `references` and `symbols`, `nya lsp`, and the Neovim plugin. `check`, `build`, `run` and
  `test` take single files alone. `nya build` and `nya run` link on `x86_64` Linux, the shipped archives of SDL and
  raylib too, through the `cc` of the machine.
- The checker, the lowering and code generation for the core, templates, generics in instances, overloads by parameter
  and by result, shapes, tags, scope parameters, `Result`, `!` and `?`, nested patterns, enums, tuples, vectors,
  constants, characters and strings with `switch` and `==`, each number type of C, the operators over whole numbers, a
  form with a value wherever an expression stands, the vertex and fragment entries of a shader and `gpu.spirv`. What is
  missing reports `not supported yet: P<n>` or stands below.
- Of the targets beside `x86_64-linux`, eight check and write their object, and `riscv32-none` checks alone. None of
  them links or runs, and `x86_64-none`, `aarch64-none` and `riscv64-none` are refused even by `nya check`, P5.
- `lib/` with `language/`, `std/`, `engine/` and `bindings/`. Of its 550 files 7 check without an error, `core.nl`,
  `io.nl` and `meta.nl` among them.

What P0's exit waits for:

- [ ] The refactor, every gate test of R-378 green. Ten that count allocator calls are red until it lands.
- [ ] `nya-sim`, `crates/cli/src/bin/nya-sim.rs`, which the gate calls for and which does not exist.
- [ ] The rows of `speedup_8`, and the ceilings of R-014 with `benches/compile_twins.rs`, which does not exist either.
- [ ] A `cargo xtask ci full` with `gate: P0` in the header, on an idle machine. It fails on every red test of P0.

### Where the language stands

Of the 337 requirements of LANGUAGE_SPEC, as the sweep of 2027-01-02 found them: 35 work, 141 work in part, 154 do not
yet, 6 were not tried and 1 is a table. A box is ticked only when every listed test passes, and 118 open requirements
have no listed test, so the ticks say less than what runs. Listed tests that carry their mark, by phase:

| phase | passed | listed | | phase | passed | listed |
| :---- | -----: | -----: | :-- | :---- | -----: | -----: |
| P0 | 16 | 36 | | P5 | 36 | 349 |
| P1a | 124 | 140 | | P6 | 43 | 205 |
| P1b | 116 | 124 | | P7 | 30 | 35 |
| P2 | 57 | 217 | | P8 | 0 | 7 |
| P3 | 72 | 154 | | P10 | 0 | 36 |
| P4 | 2 | 86 | | P12 | 0 | 1 |

P9, P11 and P13 have no listed test. The full tier writes the marks of the server, the simulation, determinism, scaling
and the fuzzers, so a missing mark there is no failure.

What a program misses most, largest first, each with its phase:

1. Printing a value that is no string: `f"..."`, `io.print_fields`, `..$Values`, R-209, R-281, P5.
2. A project: a directory as target, `build.nl`, packages, `build.target` and `build.mode`, R-008, R-260, R-286, R-440,
   P5.
3. The fields of `context` that `std` fills, with the allocators, arenas and the containers on them, `T[]` and
   `std/map`, R-200, R-188, R-248, R-277, P5; its part for threads P9. Most of `std` waits for it.
4. `assert`, `todo`, `unreachable` and `unimplemented`, R-121, R-216, P7. Gate tests of earlier phases use `assert`.
5. Parameter defaults and `meta.caller()`, R-063, P2; functions that divide signed integers, R-116, P2, whose operators
   are refused by design.
6. Struct and range patterns, `is`, patterns in `let`, `==` of structs, unions, tuples and arrays, anonymous struct
   types, `_ = call();` and `@must_use`, short function literals, `|>`, `Result` from `main`, R-212, R-110, R-237,
   R-211, R-064, R-219, R-218, R-253, P6.
7. Value parameters `$n: u64` of functions, functions that give a `type`, array lengths that are computed, `requires` on
   functions, fields and variables, `unroll for`, R-082, R-071, R-240, R-275, P3 and P5.
8. Macros that run code, and reflection: `meta.fields`, `debug.print`, R-255, R-251, R-072, P5.
9. Other targets linked and run, `@c_export` and a function given to C, assembly, R-011 to R-013, R-058, R-241, P8.
10. Hot reload, the caches and `nya watch`, R-016 to R-019, P4.
11. Threads, atomics, locks and the trap of a stack overflow, R-235, R-250, R-297, R-316, P9.
12. Debug information, `nya debug`, crash reports and error traces, compute shaders, textures, R-162 to R-165, R-208,
    R-090 to R-096, P10.
13. Property tests, `nya fuzz`, `nya bench`, simulation, R-135, R-166, R-167, R-207, P7.

## Next

### Order of work

The roadmap. A step starts when the one before it has landed, unless it says otherwise; at most ten branches are open at
once. What a step names stands below with its place and its test. Steps 1 to 4 are small changes and make the refactor
safe; steps 5 and 6 are most of the work.

**What `hello_engine` waits for** comes before all of them but a crash, by the designer, 2027-01-02. `nya check` gives
454 errors there, with the archive of SDL in place, 6 in `hello_raylib`, and one each in `hello_sdl` and `hello_cli`,
whose picture and text lie outside their own project, N0007:

- [ ] The fields that `std` declares or tags in `context`, R-200: `nya check` refuses a program with a body that names
  one, the temporary `empty_context`. `environment`, `random` and `hash_key` wait for P5 alone; `allocator`, `temporary`
  and the tagged `errors` stop at the missing `meta.Location` and behind it at P3; the types of the other 16 that
  `std.Context` declares wait for P9. They need `std/arena`, `std/allocation` and `std/start` to compile, and the `root`
  item to fill them, R-248. `Location`, 37 errors, and the other types of `std/meta`.
- [ ] `nya query context`, R-200, and the gate tests of R-200, which print by `f"..."` or write `_ =`.
- [ ] The shapes `Float`, 30, `Vector`, 15, `Numeric`, `Signed`, `Equatable` and `Hashable`, R-258.
- [ ] The rest: `maximum`, `minimum`, `zero` and `infinity` of the numbers, R-185; `assert`, `unreachable`, R-216; `_
  =`, R-064; the members of `Declaration` and `Diagnostic` and the type of a `FieldInfo` as a type, P5; and mistakes of
  `engine/` itself, such as the names of `sdl` without their scope.

1. **Crashes, wrong results, red tests.** Bugs, its first three groups, each its own commit with its failing test first.
   First `if let x := a` and `while let x := a`, which run on `.none`, then what else the sweep of 2027-01-02 found
   wrong.
2. **Correct programs refused**, what is left of the group under Bugs. The one design for how an argument is judged,
   COMPILER_SPEC, Overload and return-type resolution, is built.
3. **A gate that says what is true.** The gate of the ceiling of `debug`, under Tests and gates; the hooks installed;
   the generated programs run three ways and compared; the `interpret` target; the growth gate; and the listed tests
   that use `assert` before P7 written without it, or `assert` moved to P3.
4. **The rest of the sweep of the syntax**: `nya format` folds `defer { call(); }` into `defer call();`. Of the form of
   `@` in a `case` the designer said: "maybe we needa improve on that syntax down the line... but add it so far."
5. **Ground of the refactor**, wave 0: the corpus that reaches every function, `salsa.bookkeeping_ns`, circles from the
   syntax alone, the line budgets under Accepted on 2026-12-26, and the measurement on a quiet machine. Each may change
   what the waves do, so none is skipped.
6. **The refactor**, waves 1 to 6, its nine lanes joined into at most five branches: harness and driver; syntax and
   fold; names and check; constants; lowering and code generation. Interleaving and ThreadSanitizer tests of the pool
   before wave 2 goes on. The quadratic costs of Speed and memory go with the lane that owns the file. No step of it has
   landed since 2026-12-26. The row `stage.check` rose from 6.21 to 7.07 million instructions with the features of
   2027-01-02, nearly all of it the prelude's new declarations, which each program pays for: the names and check lane
   takes that back.
7. **P0's exit**, above, and the speedup reported to the designer, allocations and threads apart, on a quiet machine.
8. **P1a and P1b closed**: the 16 golden cases, `first_light` against its C twin, and what of the core is missing. Then
   the messages: names of types, candidates and foreign spellings, no harmful edit, all cases of a `switch`, and a
   golden for each code.
9. **P2**: parameter defaults, R-063; unused imports, R-124; `@implicit`, R-279; the small prelude, and the functions of
   `std/math` that divide signed integers. Then P3: `release` whole, `tail`, the interpreter over all of it.
10. **P4**: the spike of ORC with `std/hot` first, then the caches, hot reload, and the server under its limits, see The
    language server.
11. **P5**: trust and grants first, R-081, R-307; macros, generics checked once, reflection, `build.nl`, `context`,
    `f"..."`. The library wakes up here: `lib/std` checks file by file, and the list at the end falls.
12. **P6 to P13** as PROJECT_SPEC, Phases, has them. The machines that P8 and P13 need are a question now, not then. The
    ESP32-C3 waits for P8: code for `riscv32-none`, `@c_export`, and 63 places of `lib/` that assume 64 bits.

From each phase on, the 40 programs of the review and every open entry of its own sections below are part of its exit.

### Accepted on 2026-12-26

The designer's answers stand in the specs, PROJECT_SPEC, Decisions. What each asks of the code, in the order of work:

- [ ] With step 1: a statement without effect, `a + 1;`, refused, R-064, after a count over `lib/` and the goldens of
  what it hits. The pattern that takes every value, R-212, stands first under Bugs.
- [ ] With step 2: the variable of an untyped range, R-261, `for i in 0 .. 4 { g(i); }` over `g := fn(x: u8)`, is N0009
  today; a batch function that travels with its element, R-222; a bare name as the last arm, R-046, which covers a
  closed enum already and is N0035 over a number.
- [ ] With step 4, the syntax: members named by reserved words, R-122, of which a field `type` checks and a variant `if`
  is N0003; a string literal in a hole, R-281; a label on a declared form, R-230; statements, arms and blank lines in
  `nya format`, R-004, which rewrites `lib/` once.
- [ ] Steps as instructions and bytes, and 1 GB for all evaluations of a process, R-080, with the refactor of the
  constants. Its test: 40 constants of 1 GB each, behind one hover.
- [ ] `trap` events, helps in `short`, `NO_COLOR` and `FORCE_COLOR`, the hint for `--format`, R-336, with the messages.
- [ ] References and rename under 500 ms at a million lines, 0.3 to 1.1 s today, with rows in `benches/budgets.toml`.
- [ ] For P5, the designer's choice: `build.test` takes the name of the prelude's tag `test`, N0030 at
  `test` of `lib/std/build/index.nl`. Proposed is `build.tests(builder, .{ ... })`, with R-009 and R-440 changed to it.
- [ ] Before P5: `trusted` in `nya lsp` and the plugin, R-081; grants from the root alone and `out/generated/`, R-307.
  At P5: `unroll for:label`, spliced arms, R-255.
- [ ] `core.nl`'s `Result.(_!)` takes the `site` of R-036.
- [ ] The log of PROJECT_SPEC split into `docs/decisions/<day>.md`, and with it `xtask/src/change.rs`, `documents.rs`
  and `parent.rs`, which read it there.
- [ ] `cargo xtask ci night` and the reduced budget of `ci full`; the ceiling of 1.5 for tests and tooling in `cargo
  xtask lines`, which stands without it, 1.42 on 2026-12-26; and the raise of 2%.

### Open branches

Seven of the ten from 39b222485, by the designer, 2027-01-02, three of them for what `hello_engine` waits for, the
others for bugs:

- `feat/parameter-defaults`: parameter defaults, `meta.caller()` and `Location`, R-063.
- `feat/number-shapes`: `Float`, `Vector` and the other shapes of R-258, and the constants of the numbers, R-185.
- `feat/assert`: `assert`, `todo`, `unreachable`, `unimplemented`, R-121, R-216, and `_ =`, R-064.
- `fix/crashes`, `fix/wrong-results` and `fix/refused`: the first three groups under Bugs.
- `fix/messages`: LANGUAGE-1 to 8 of the reviews of 2027-01-02.

A branch stands in a worktree under `.claude/worktrees/`, on this machine alone until it lands; its entry goes
when it does.

On `origin` `master` is the only branch. Unfinished compiler work is kept under `refs/parked/1225/`, on this
machine alone, each with its name, and `.git/branch-backup-2026-12-25/` holds a bundle. `git log master..<ref>` says
what one holds.

A branch whose content landed, was replaced or waits for a later phase is a ref under `refs/parked/<old name>`, kept
local. `git for-each-ref refs/parked` lists them, and `.git/findings-2026-12-25/branches.md` holds the verdict on each.
What is worth taking:

- First after the refactor: `wip/prelude-scalars`, its commit
  b131aafaf; then the four commits of `wip/prelude-format`, once files of `std/` load by need, R-258.
- `wip/editors` 898c198ea, Emacs and VSCodium, after the refactor: a first review, `properties grammar`, determinism,
  checklist, clippy. R-441, new on that branch, may be taken twice, and its VSCodium test adds about two minutes to a
  run.
- With the library: `wip/raylib-targets` 7a2df0537, its last commit alone; `wip/raylib-targets-waiting`, whose headers
  may now be downloaded; `wip/std-prelude-2`, until `or_error`, `map_error` and `String.copy` are ported
  from it; `wip/one-file`, which holds `examples/image`.
- At their phase, gate tests: `wip/p5-gate-macros-prefixed-literals-and-std-core-templates`, 18 tests that can be listed
  now; `land/gates` for P7; `wip/p8-gate-nc-ns`; and `wip/p9-gate-assembly` to `wip/p13-gate-assembly` with P13's two
  others.
- The rest is replaced by what landed or by a branch above, and may go: `part1-before`, `wip/p2-resolver` 503bcdda5,
  `wip/p3-values`, `wip/p5-char-t33`, `wip/p5-format-land`, `wip/p5-format-scalars`, `wip/p7-gate-assemble`,
  `wip/triangle-frontend`, `wip/triangle-spirv`, `wip/triangle-sdl`,
  `wip/triangle-std-by-need`, `worktree-agent-a474f734f93d5f3b5` and `wip/text-logo`.
- Without a verdict yet: `wip/prelude-char`, `wip/build-speed` and `refactor/harness-local`.

### Bugs

Each has a program or a place in `.git/findings-2026-12-26/<area>.md` under the id in brackets, on this machine alone,
so the line here says enough to find it again. A fix starts with its failing test. Within a group the order is the
order of work.

Crashes, before any other work:

- [ ] `cargo xtask ci full` is red on `master`: the fuzz target `expand` panics over each file that opens with a scope
  with parameters, "a declaration of the core reads as a expression_statement: scope main;", four inputs of
  `lib/std/`, 2027-01-02. Whether the expansion or the target's comparison is wrong is not looked at yet. The inputs
  are in `.git/findings-2027-01-02/fuzz/`, and `cargo xtask fuzz expand <input>` replays one.
- [ ] A build under a limit of address space ends in exit 4 where a lower and a higher limit pass: `ulimit -v 1700000;
  nya build main.nl` of three lines did so in 5 of 6 runs on 2027-01-02, "no memory for 136 bytes beside the 1740800000
  bytes held", and 1,600,000, 1,650,000, 1,750,000 and 1,800,000 passed in all 24. It is likely mimalloc's reservation
  of 1 GiB. It is to build with less.
- [ ] `nya lsp` checks that there is memory before it parses a message; where other threads take it in between, the
  parse can still end the server, with the report.
- [ ] `a_check_refused_its_memory_ends_alone_and_the_next_request_is_answered` fails on a machine under load, 12 of 157
  runs, and 9 of 156 since the settled check: the check of `big.nl` still holds what memory
  there is when the hover over `main.nl` asks for a few KiB, and that request ends with "internal error: no memory for".
- [ ] A stack overflow is to be reported as a trap, "stack overflow in `triangle`", and not to die by SIGSEGV, R-316,
  P9: `const down := fn(n: u64) -> u64 { return down(n + 1) + 1; };` (PROGRAMS-3, TRIAGE-8).
- [ ] A self call that reads an array parameter taken by value by its index, `return f(table, count - 1, total +
  table[count % 4]);`, keeps its frame, since the index takes the array's address, and dies by SIGSEGV 3,000,000 deep.
- [ ] A waiting `defer` that does nothing still holds the frame, R-390, P6: a self call behind `defer nothing(count);`
  is no tail call. P6 decides when a `defer` counts as live for an argument that is a block or an `if`, for one with
  arithmetic, which may trap, and for a callee whose side is dropped by a constant that names another constant. It may
  not ask for the check of the deferred function's body while its caller's input is built: that refused a valid
  program, now the test `a_constant_that_a_deferred_function_reads_is_no_cycle`.

Wrong code or wrong results, before anything else but a crash:

- [ ] A pattern that takes every value is taken by `if let`, `while let` and `let ... else` over an optional, R-212:
  `let a: ?u32 = .none; if let x := a { ... }` runs its body, `while let x := a { ... }` never ends, and `let x := a
  else { return; };` falls through. Each is to be an error at the pattern with the fix `.some(x)` (BODIES-5).
- [ ] `==` declared on a distinct type leaves the `!=` of its number: with `const M := distinct u32; const M.(_ == _) :=
  fn(a: M, b: M) -> b8 { return true; };`, `a == b and a != b` is true. R-192 derives `!=` from `==`.
- [ ] A value from C that its type cannot hold is used as it is, R-329, R-330: after `memset(&mut flag, 2, 1);` over a
  `b8`, `flag == true` and `flag == false` are both false, and a `char` and a type with a `@niche` take any bytes too,
  from a C function or loaded through a pointer. A closed enum traps with `tag` in a `switch` alone: after `memset(&mut
  e, 7, 1)` over `enum u8 { a = 0; b = 1; }`, `e == .a` is false and `let c := e;` passes. Each is to trap with `tag` at
  its first read.
- [ ] `for` never calls the `end` of a walk, R-194: a walk with `const Once.end := fn(walk: *mut Once) {
  io.println("end"); };` prints nothing. It is to run once on every way out of the loop.
- [ ] A field default that prints runs in the program, R-326: `const S := struct { a: u32 = p(); };` over a `p` that
  prints, and `S.{}` prints. It is to be a constant of compile time, and an error where it is none.
- [ ] `"\033[0m"` is read as `\0` and `33`: refuse a digit behind `\0` (MESSAGES-22).

Correct programs refused:

- [ ] An untyped number beside an operand of `noreturn` does not take its type from the place or from the value beside
  it, R-061: over `const K := distinct s32;`, `let x: K = 1 + { return 3; };` is N0009 and `k + (1 + { return 3; })` is
  N0015, where `1 + (if t { return 3; } else { 2 })` is accepted in both; an own operator, a `distinct` float and an
  optional as the place do the same. To let the place decide, as it does beside another untyped number, is not enough:
  over 44 operator expressions in 32 places it accepted 75 wrong ones, `let x: f32 = 1 *% { return 3; };` among them,
  since nothing looks the operator up beside `noreturn`, and refused 18 that check. It wants one rule for how an
  operator is looked up there. The attempt and its comparison are in `.git/findings-2027-01-02/noreturn-operands/`.
- [ ] An alias of `type` is not followed as the type of a parameter: `const Kind := type; struct(T: Kind)`.
- [ ] A run time parameter of a generic function that takes a name again, `fn(T: type, T: s32)`, is found only once the
  function has an instance, R-210, `check/names.rs`.
- [ ] An operator attached to a generic type, `const V.(_ + _) := fn(a: V($T), b: V(T)) -> V(T)` over `V := struct(T:
  type)`, is refused at its declaration with N0012, "`V` takes 1 arguments, given none", A92; the index operators take
  the right path (PROGRAMS-4).
- [ ] `*u32` is refused where a `?u32` or a `Result(u32, E)` is wanted, R-283, R-120: `const f := fn(p: *u32) -> ?u32 {
  return p; };` is N0009. The value behind the pointer is to be read and wrapped.
- [ ] A `b8` constant as a pattern, and a String constant inside a tuple pattern, are read as new names, R-212: with
  `const GT: b8 = true;`, `switch true { case GT: ...; case _: ...; }` is a false N0030, and so is `case (A, 1):` with
  `const A := "a";`. Each is to match by value (A87).
- [ ] Branches take what the call in them alone does not, PROJECT_SPEC, Decisions, 2026-12-31: `id({ l.at() })` over a
  reading and a writing `at` is a value where `id(l.at())` is N0018, `let z: f64 = 2 - ({ mk(3) });` over an `mk` of an
  `s32` and of a `u64` converts where `2 - mk(3)` is N0009, and `wrap({ mk(3) })` over `fn(a: ?$T)` passes. Both want
  one answer: R-282 is to say whether a call alone has such a default too.

Wrong behaviour of a command:

- [ ] A build that is killed leaves its files of 16 hexadecimal digits in `out/cache/`, and nothing removes them: with
  the cache of R-017.

`nya bind` and clang:

- [ ] A macro that doubles quotes, used on some 1,000 lines with strings just under 65,536 bytes, keeps clang busy for
  an estimated minute for each target of a `nya bind`; it ends.

Accepted without a word:

- [ ] The audit of 2026-12-24, run again on 2027-01-02, each with its program in `triage.md` (TRIAGE-7). Still accepted:
  A74 for a variant and a constant, A77, A78, A81, A83, A129, A131 to A133. Still refused or told wrongly: A35, A45 to
  A47, A68, A76, A89 to A91, A93, A95, A99 to A106, A108 to A110, A124, A135, A137 to A139. Not run again: A12, A50 to
  A53, A82, A97, A107, A125, A127, A136, A140.
- [ ] A payload of `noreturn` can be built, R-215: over `union { done: u32; never: noreturn; }` and a `stop` that never
  returns, `return .never(stop());` checks, and so does one over a payload `union {}`. It is to be an error.
- [ ] A generic body may use an operator that its clause does not grant, R-084: `fn(a: $T, b: T) -> T requires T: Same {
  return a + b; }`, where `Same` has `==` alone, checks at its definition.
- [ ] An `end` of a walk with a wrong signature, R-194, and two imports that bring one form, R-270, are accepted without
  a word. Each is to be an error.
- [ ] An unused import, R-124, P2 (LANGUAGE-1-2, A75).
- [ ] Golden cases that want an error and get none, 54 on 2026-12-26, the list in `test-strategy.md`: five indexes in
  one `(_[_])`, one whose body is its own shape, R-270; a `b8x4` of `true` and `false`, R-030; a generic body that
  divides under `T: Integer`, R-223; a scope named unlike its file, R-238 (TEST-STRATEGY-3). A constant that hides a
  name of the prelude is N0030 since.
- [ ] A user's `@implicit` function, R-279, is not used and not reported: its use is a false N0009 (LANGUAGE-1-3,
  RESOLUTION-11).
- [ ] A dropped `Result`, `work();`, R-064, and two `*mut` arguments that alias, R-087, both P6. The first is one small
  check: pull it forward, since each program written now collects errors that P6 will refuse (LANGUAGE-1-7).

Missing and in no list until now:

- [ ] `(_ in _)` and `is` in the prelude, R-269, so that the spec's own `(_ in _)` is N0024 today; `return tail`, R-390,
  P3 (LANGUAGE-1-4, LANGUAGE-1-8, LANGUAGE-2-8).
- [ ] `flags & ~1` is refused, since `~1` folds to -2, R-261, which no unsigned type holds, while `flags & ~(1 << n)`
  and `flags & ~u32.(1)` check. The error says "`-2` is out of the range of `u32`" and names no way out.
- [ ] `nya query data <file>` answers "no query" where a command of a later phase says so, R-337 (LANGUAGE-2-14).

Found by writing `tests/syntax/exposition.nl`, LANGUAGE-1, section 7:

- [ ] A range `a .. b` or `a ..= b` in a file that imports `std`, `std/sql`, `std/iter`, `std/gpu` or `std/text` is
  refused with "not supported yet: P5" at `Index` of `lib/std/index/index.nl`, and works without the import.
- [ ] The checker refuses overloads of `T.(_)` and `(_ in _)`; and a scope's own precedence groups, R-269. Each is
  built or told as a form of its phase.
- [ ] Characters and strings, what waits for library code, since the work was on the compiler alone:
  - `Order`, `char.compare`, `String.compare` and `meta.same`, R-110:
    `r110_strings_compare_by_bytes_pointers_by_pointee_and_nan_unequal` and
    `r110_equality_over_strings_pointers_and_floats_and_none_over_slices`.
  - `String.view`, `String.copy` and the functions of `std/text`, R-107: `r107_text_views_at_run_time`.
  - `text.join` and the arena it writes into, R-112:
    `r112_strings_have_no_concatenation_operator_and_join_into_an_arena`.
- [ ] A `char` constant as the value an enum states, `const C: char = 'a'; const E := enum u8 { a = C; };`, is told as
  "not supported yet: P3", where a type error would be truer.
- [ ] A character beside a branch is refused in five forms whose folded form is taken, R-100: `'\u{E9}' + (if c { 1 }
  else { 2 })` into `u8`; `'a' + (if c { 1.0 } else { 2.0 })` into `f64`; `'a' + (if c { 'b' } else { 'c' })`;
  `'a' + (if c { 'b' } else { 3 })`, while `'a' + (if c { 3 } else { 'b' })` is taken; and a branch of characters beside
  a number, `(if c { 'a' } else { 'b' }) + 1`. The wrapping operators
  refuse the forms with a branch of characters too.
- [ ] An argument and its untyped number, of the review of 2026-12-31: with an own `(_ + _)` of a distinct `M`, `1 + ({
  3 })` runs the operator where `1 + 3` is folded; `let x: u8 = 1 << ({ 2.0 })` is N0015 over `s32` and `s32` where `1
  << 2.0` names the float; and `({ 7 }) % 2` into an `f64` says that no `%` takes two `f64`.
- [ ] A string inside another pattern, `.name("a")`, and a constant of a string that the interpreter gives its value are
  no `case` yet, R-212, P6. A `switch` over a string takes a literal and a constant whose value is one.
- [ ] `nya format` leaves a `T.{ ... }` where `T` is expected anyway, `return Size.{ ... }` in a function that gives a
  `Size`, where R-102 has it write `.{ ... }`: fields and arguments need their types, which the formatter does not have,
  R-004. `r102_format_writes_the_placed_literal_and_the_short_field_form` holds it, P3.

Limits met, each a dead end that names a phase which will not lift it:

- [ ] 1,024 bindings of a generic candidate, `check/candidates.rs`: stated in COMPILER_SPEC with an error of its own
  (RESOLUTION-10). Stops in the checker still say "P2" for work that the resolver was to bring: build each or name its
  phase (RESOLUTION-17).
- [ ] `c_uint`, C's `unsigned int`, and each other distinct integer, R-044, stops with "not supported yet: P2" as the
  value or the count of a shift, `count << 2` and `value << count`, as an index, `values[count]`, and as the end of a
  range, `values[0 .. count]` and `for index in 0 .. count`. What a binding gives as an `unsigned int` needs
  `u32.(count)` there until each is built.
- [ ] In a shader, a plain `for` is refused as "a pointer to what no slot binds", at the entry's name and without its
  line; `@gpu.target(4000000000)` is accepted. P10; R-091 is to say that a `for` over a range is allowed, recommended
  (SPIRV-BIND-8, SPIRV-BIND-11). 900 random shaders passed `spirv-val`, and the 500 that ran gave what the CPU gives.
- [ ] `case 0 if (x: T): 1;` is taken by the tree-sitter grammar and refused by the hand parser, PROJECT_SPEC,
  Decisions, 2026-12-30.
- [ ] The tree-sitter grammar refuses a right statement behind a form's `}` on its line, `if a { b(); } let c := d;`,
  `for a in b { } let c := d;`, `if a { b(); } defer if a: c();`: its token for a word behind a block takes the reserved
  word. `parse_compare` skips such texts, `SkippedReservedAfterBlock`. A second token for each such word, `/[ \t]*let/`,
  was tried on 2026-12-30: it outranks a longer name that starts like it, so over 30 files of the library no longer
  parsed.
- [ ] The tree-sitter grammar takes `and` and `or` behind the `}` of a form outside a guard's top level, `let x := if b
  { c } else { d } and e;` and `f(if a { b } and c)`, and the hand parser refuses them; likely `_word_after_block`,
  which matches reserved words.
- [ ] The tree-sitter grammar takes `unroll for:a b in c { }`, and the hand parser refuses the label.
- [ ] After an error in an arm that has no `certain` fix, what follows the arm is silent, an independent slip too,
  R-142: `case 0: switch k { case 1; 2; }; bad; case _: 3;` says nothing of `bad`, `cases_push` in `syntax.rs`.
- [ ] `case 0 const f := fn(T: type) requires T: Numeric { };` lacks the arm's `:` alone and gets no fix, since the `:`
  of the clause is taken for the arm's.
- [ ] An `else if` chain of 265 arms is "nesting deeper than 256": parse the chain in a loop (SYN-14, LSP-MEM-12).
- [ ] A source past 4 GiB is an internal error of `nya check`, `SOURCE_LENGTH_MAX` (LSP-MEM-9).

Left of the reviews of the crash stack, found on 2026-12-25 and not run again since:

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
- [ ] Found by the fifth review, `.git/findings-2026-12-25/review-crash-stack-3.md`, inputs beside it:
  - Which errors a circle through clauses gives, and how many, follows from the order of the declarations,
    `order-count-0.nl` and `order-code-0.nl`: 74 of 300 random programs with circles, 29 on the parent, R-142, R-198.
    `circle_meet` reports the circle met first.
  - The bound of 4,096 lists of arguments, R-311, narrows the language: a program of 5,000 calls whose arguments are
    written over `T` ends and is N0050, `grown_refused.nl`, where the parent accepts it. For the designer to know.
  - `order-code-2.nl`, 17 lines with a circle, takes 1.5 to 4 seconds, where 0.02 did before: the evaluation runs to the
    limit of 1 GB, N0048, before the circle is reported.

### Error messages

Measured with 341 faulty programs, of which 280 gave a diagnostic; judged by one reader but for the edits, which were
applied and checked. The place is right in 91%, one mistake gives one error in 95%, no compiler word stands in 92%, the
message says what is wrong in 77% and how to mend it in 28%. All five hold for 23%. None of the programs ended the
compiler. So the messages point well and help badly: that is the work. Causes of 2026-12-24 that are still open are in
`.git/findings-2026-12-24/error-messages.md`: of 59, 4 are fixed, 1 in part, 54 open with the same text as then. All may
start, and one constructor of a diagnostic that demands a help comes first: 199 places raise an error without one.

- [ ] Two types of one name in two files read "expected `Point`, found `Point`". R-140 wants the scope path. One
  function names a type for a message, in source syntax, `u32[4]` and never `Array(u32, 4)`, never an empty name
  (MESSAGES-1, MESSAGES-12, BODIES-11).
- [ ] "insert the missing `;`" is offered inside foreign syntax, `x: f32,`, `return a, b;`, `Kind::small`: 16 programs,
  and none checks after it. R-141 has the rule since 2026-12-26 (MESSAGES-3).
- [ ] `nya fix` applies `certain` edits that leave the file broken: `scope "main";`, a stray `};`, `n is not 3`. Three
  of ten. Seventeen of 23 `suggested` edits are nonsense (MESSAGES-4).
- [ ] A misspelt name never gets the right one, 0 of 24, R-140, P2. A table of the names other languages use, `i32`,
  `int`, `string`, `null`, `println`, beside the closest name, about 60 rows, read by the parser too: the largest lever
  on the 28% (MESSAGES-13).
- [ ] One misspelt name is an error at each use, R-142: `let c: u32 = nope + nope;` is two, 10,000 uses are 10,000
  (MESSAGES-13).
- [ ] A `switch` names the first missing case alone, R-143: name them all up to a cap, one edit adds them
  (MESSAGES-5).
- [ ] A refused conversion is marked at the type and not at the value, R-143 (MESSAGES-6).
- [ ] "not supported yet" is no diagnostic: under `-format json` the summary says `"errors":0` with exit 2, and no event
  says why. And a foreign spelling, `u32?`, `u32 | String`, is an error with nya's own, never a phase (MESSAGES-7).
- [ ] "not supported yet" stops at the first form and hides every type error of the file, so moving one program to what
  works took a run for each form. Collected as diagnostics with a place, beside the others (PROGRAMS-7, PROGRAMS-6).
- [ ] The phase a notice names is that of the Plan since 2026-12-31 for most forms. `u32?` still names P1a, and `_ =
  f();`, `assert` and a forward declaration read as the user's mistake. One table from form to phase, compared with
  PROJECT_SPEC's Phases by `cargo xtask ci` (LANGUAGE-1-10, LANGUAGE-2-9).
- [ ] An error inside a user's template points at the use and names neither the template nor the quote, R-272. The first
  mistake everybody makes, `c` for `$c`, reads "no value named `c`" at a line without a `c` (LANGUAGE-2-6).
- [ ] `12kilo\ meters`, padding in the suffix of a malformed number, gives two errors for one slip, R-142, R-262.
- [ ] A syntax error in a body hides each type error of the same body, R-142 (LANGUAGE-2-7).
- [ ] A shader call that breaks several rules gives an error for each, R-091 wants the first (LANGUAGE-2-11).
- [ ] Diagnostics print absolute paths and traps the written one. Both print the written one, R-140, before more goldens
  are blessed (MESSAGES-11).
- [ ] "was ended by a signal" names no signal, though it is known (MESSAGES-9). A trap says
  neither index nor length, and is no `trap` event under `json`, R-336 (MESSAGES-10).
- [ ] One mistake gives several errors for `while heap.pop()`, a branch error with uses behind it, and one missing C
  library, 20 errors inside `lib/bindings` and none at the user's import (PROGRAMS-9).
- [ ] An ambiguous call as an operand is told as "2 operators `==`" (TRIAGE-13). A group literal gets a second, false
  N0003 (TRIAGE-14).
- [ ] A statement on the line of a closing `}`, `if a { } print.line("x");`, is the message met most often while writing
  programs, and it speaks of "a space between the form's word and its operand", R-270 (PROGRAMS-13, BODIES-10).
- [ ] Memory that runs out, a mistake of nobody, is told as an internal error to be reported (BACKEND-8). A compile time
  loop without an end is silent for 14 s (PROGRAMS-14).
- [ ] A form of a later phase in one constant hides the errors of every other constant (QUERIES-5).
- [ ] An index of the wrong kind reads "no overload for `Array(s32, 3)` takes a literal" (BODIES-6).
- [ ] `@c_import const f := fn() -> void;` reads "a function with a body": the mistake is `:=` for `:`
  (COMPILER-SPEC-9).
- [ ] A file with a byte order mark gives two false errors, A45, and one in UTF-16 one for each two bytes (MESSAGES-14).
- [ ] The promised help of R-261 at `0 .. 4` into a `u32` is missing (LANGUAGE-1-9); a named argument is a bare parse
  error, R-063 (LANGUAGE-1-12).
- [ ] Small ones: "takes 1 arguments" in six places; every wrong `mut` speaks of parameters; a wrong field of a mark
  is marked at the `@`; two equal functions are told in a sentence that names neither; invisible characters are shown as
  nothing; `--format json` and `--help` get no hint; `short` drops each help; 200 KB of junk give 23 MB of errors
  (MESSAGES-16 to 22).
- [ ] Goldens: 27 of 51 codes have no file in `tests/diagnostics/`, R-145: `N0002`, `N0014`, `N0018`, `N0021` to
  `N0029`, `N0033` to `N0045`, `N0049`, `N0051`. They are written once the two entries on names and paths above have
  landed, or each is written twice. The 341 programs become a corpus with the wanted code, place and count: two minutes
  a run.

### The command line and the language server's answers

Framing, cancels, surrogate pairs, 23 sessions of random edits against a fresh server, 30 renames, two builds at once
and a full disk were tried without a fault. No crash, no lost file.

- [ ] Definition and references answer nothing right behind a name, `shape|`, which is where the cursor is after typing,
  and hover answers for the call around it: the range is half open, `query.rs`. R-439 states the rule since 2026-12-26
  (TOOLS-2).
- [ ] Completion inside a struct literal offers 79 wrong names, imports and keywords, and no field, against R-439's
  "left out, never guessed". `Type.{` can be answered today (TOOLS-3). No hover on a field's name there (TOOLS-7).
  Behind `box.` it offers the fields and leaves out the attached functions, R-146, `box.area()`.
- [ ] The replay line of a crashed `nya run` with arguments for the program puts the seed behind `--`, so it does not
  replay, `replay_line` (TOOLS-1).
- [ ] One `.ni`, `.nc` or `.ns` file stops `nya format` for its whole directory (TOOLS-4). One `.nc` anywhere below
  stops `nya query symbols` and `references` too, R-340: "not supported yet: P8", without the file's name. Such a file
  is to be passed over and named.
- [ ] `nya check main.nl -compiler_fault nonsense` exits 0: a probe that does not exist is to be an error of the command
  line, since a test of the crash funnel that misspells one proves nothing.
- [ ] `nya fix` changes imported files and names none of them (TOOLS-5); `nya bind` does not name what it wrote, and
  keeps two headers of one name apart only where `-name` is given (TOOLS-12).
- [ ] `nya fix` picks its edits in quadratic time, 1.07 s for 32,000 (TOOLS-15).
- [ ] `nya help` and `nya --help` are errors, and help lists commands that only refuse (TOOLS-8). `nya query references`
  wants the whole signature and an empty answer says "query: cold" alone (TOOLS-13).
- [ ] Small: a run whose output pipe closes ends in exit 1 without a word (TOOLS-10); arguments behind `--` that are not
  UTF-8 are refused (TOOLS-11); commands that need no directory fail in a deleted one (TOOLS-14); an absent key of the
  settings turns hints on again, A125, and an address that cannot be read is dropped in silence, A140 (TOOLS-16); the
  Neovim plugin falls back to the debug binary (TOOLS-20).
- [ ] The server builds the line table anew for each answer, and publishes every open document after each edit
  (TOOLS-17, TOOLS-18).
- [ ] As gates: random edits against a fresh server, which found nothing in 23 sessions and is 100 lines; a rename and
  its way back over a corpus; every request at every byte of a file.

### Left of `nya test`, R-009 and R-443

The core landed ahead of P7 on 2026-12-31: `#test` functions without parameters, `-only`, `-match`, `+check`, a process
for each test and the marks of those that passed once. All below is refused as not supported yet or named here.

- [ ] A test that never ends keeps the run waiting: the time limit of 60 s, `timeout` and the line about a test that
  still runs need a process that `Processes` can end, `harness/src/sim.rs`, whose `run` takes no limit.
- [ ] Refused until P7: a test with parameters, `coverage`, `affected`, `reference`, `mutants`, `-seed`, `-replay`,
  `-input`, and `testing.Test` with its `cases`, `seed` and `timeout`. Doc examples are no tests yet, and `sim.run`,
  `testing.main` and `testing.boundary`, R-334, have no root.
- [ ] `testing.Test` is to become what the prelude's `#test` gives, the item `test` for `test_tag`: it needs `std/time`,
  so the prelude would load 311 files for every program. Either the fields move or the loader reads a tag's file only
  where the tag is used.
- [ ] `#traps`, R-207: `std/test/tags.nl` names `meta.TrapKind`, which `std/meta` does not declare, N0008.
- [ ] A failed test says that it returned a failure and neither which nor its trace, R-242, and `Result(void,
  error.Error)` waits for P6. The rule on what a `#test` stands on is the checker's own until `testing.Test.check`
  states it, R-175.
- [ ] `s28_test_constant_false_assert_error` of the golden document waits for `assert`: it expects N0048 and gets N0003,
  as `assert` is no form yet.
- [ ] A marks file below which no program is left is read by no run, so its marks go without a word. A run over a
  directory, P5, can find it.
- [ ] A run ended from outside, by Ctrl-C, leaves its executable in `out/cache/tests/`, as a build leaves the linker's
  file.
- [ ] `#test` on a function in a body is refused as P7, though R-009 takes one wherever it stands.
- [ ] No `assert` and no `testing.check` in a test before `std` checks: a test fails by a trap or a returned failure.
- [ ] A directory as the target, P5: one run then judges the marks of every program in it.
- [ ] `lower/test_root.rs` and the item `test_tag` go once `meta.tagged`, `meta.Declaration` and the root of `std/test`
  stand, `temporary(test_root)`.

### The language server: is it fast enough

To 100,000 lines, yes. At a million an edit just meets R-312's 50 ms or misses it. Measured on 2026-12-26 with a release
build at a load of 35 to 73, in ms, p50 and p99, where a p99 is about the worst of 50 to 100 tries:

| what                              | 10,000 lines | 100,000   | 1,000,000 | asked, R-312 |
| :-------------------------------- | :----------- | :-------- | :-------- | :----------- |
| first diagnostics after opening   | 29           | 135       | 471       |              |
| edit of a body to its diagnostics | 3.3, 20      | 4.6, 14   | 20.5, 49  | 50           |
| edit of a signature, all users    | 4.3, 6.5     | 9.2, 18   | 97, 219   | 200          |
| hover, at rest and behind an edit | 0.1, 1.4     | 0.1, 3.6  | 0.1, 27   | 50           |
| completion, the same              | 3.9, 5.6     | 4.8, 7.8  | 14, 39    | 50           |
| references and rename of a function | 6, 23      | 57, 64    | 292, 658  | none         |
| memory at the start and the end   | 282, 430 MB  | 288, 580 MB | 0.9, 1.7 GB | 1.2 GB   |

A million lines of small functions, which code looks more like than the corpus, end at 2.45 GB, and a body edit there
has a p99 of 56 to 95. 2,000 edits in a row leak nothing.

- [ ] An edit waits for a serial walk over all files before its own check starts, 17 of the 22 ms at a million lines,
  `language_server.rs`: the open file first, the rest behind it. Depends on nothing (LSP-MEM-2).
- [ ] Every edit asks the whole program again, 0.23 to 1.1 s of CPU at a million lines where the budget says 12 to 19
  ms: one answer for each file over the hashes of what it asked, and `lib/` at a high durability. With wave 5
  (LSP-MEM-3).
- [ ] What a rename or a search took is never given back: `free_pages_return`, `nya_native/src/memory.rs`, has no
  caller, though COMPILER_SPEC wants the pages returned when idle (LSP-MEM-4). Both load the project a second time, even
  for a local name, which the server's own database can answer (LSP-MEM-5).
- [ ] A runaway constant withholds the other errors of its file for 17 s, A17, A61: publish what needs no evaluation
  first (LSP-MEM-6).
- [ ] Rows in `benches/budgets.toml` for the CPU from an edit until the server is quiet and for its memory. None holds
  either, so the first two entries went unseen (LSP-MEM-11).
- [ ] The tests of R-312 are listed at P5. One run by hand on an idle machine comes before wave 5, to know whether the
  p99 is the compiler's or the load's.
- [ ] Not measured: the edits of a paste sent one by one, five loose files beside a project, the attached check of
  R-351.

- [ ] After an edit that makes a circle, `Loaded::unasked` in `loader.rs`, which the server calls in
  `language_server.rs`, cannot be cancelled and holds the first database: at 200,000 functions the hover after the next
  edit takes 71 ms, where it takes 1 ms, and memory reaches 4.6 GB while typing over a million lines, 2.7 GB at rest. A
  crash in it is only logged.

### Tests and gates

Do we have enough tests? In number yes: 4,275 test functions on 2027-01-02, 1,324 named for a requirement and 139,000
lines of tests on 2026-12-26, over 137,000 of compiler and tooling. In kind and in what the gate asks of them, no.
Present: unit, golden, fuzz, seeded simulation, differential, property, determinism, scaling of allocator calls,
mutation, benches, Miri for `memory.rs`. What is wrong with them, then what is missing.

Every test ran on 2026-12-26 on `master`, `cargo test --workspace --no-fail-fast` in a fresh clone: about 850 fail, and
all but one, fixed since, are listed gate tests that wait: 316 for P5, 161 for P6, 101 for P2, 97 for P3, 82 for P4. Of
the phases that are said to stand, 12 of P0 fail, see Bugs, 10 of P1a and 14 of P1b. Two more of `tests/shipped`,
`a_window_opens_through_the_binding_of_sdl` and `r403_a_library_only_a_function_main_never_reaches_calls_costs_nothing`,
failed in a fresh clone, most likely for want of `cargo xtask archives`: a missing archive is to be told as one.

- [ ] The comment and the message of `r014_cold_debug_build_of_1m_lines_on_8_cores_under_6_s`, `tests/determinism.rs`,
  say that a first miss of the gate moves `debug` to TPDE. Since TPDE failed its trial on 2026-12-31, R-294, it does
  not. Its name says 6 s, and the gate in `benches/budgets.toml`, which it reads, is 1 s since 2027-01-02. The test is
  a gate test, so its text and name change with a dated decision and a new hash.
- [ ] Six listed tests of P3 run programs with `assert`, which the Plan gives to P7, R-121, so they cannot pass in their
  phase: four of `tests/frontend/meta.rs`, `r266_zero_of_an_optional_pointer_is_none_and_of_a_bare_pointer_an_error`,
  `r266_default_is_the_declared_default_before_zero_bytes`,
  `r327_compile_time_pointers_compare_and_order_only_within_one_provenance` and `r331_bytes_views_only_plain_values`;
  `r254_optional_pointer_is_one_pointer_and_other_optionals_carry_a_tag` of `tests/frontend/layout.rs`; and
  `r045_matrices_multiply_column_major_and_trap_past_the_last_column` of `tests/backend/lower.rs`. Three of P5 and two
  of P6 do the same. Either the form moves ahead to P3 or the programs do without it.
- [ ] R-172, R-173, R-174, R-176 and R-379 stand in no row of the Plan. PROJECT_SPEC says so of them on purpose, as
  `std` and the engine's `ui`, and their golden cases are `phase: std`, which the runner never runs: each needs a row
  before its module is written.
- [ ] The open tests of P1a and P1b, which each run of the gate writes to `target/ci-open.txt`, are down to those that
  wait for something. P1a: the two `r294_debug_...` on `first_light`, a program that `examples/` does not hold yet, step
  8; `r346_model_and_generator_read_no_checker`, `r346_model_c_twin_...`, the two `r346_planted_...`,
  `r007_parse_differential_...` and `r004_generated_programs_format_...`, which end with the stubs of the generator and
  the model. P1b: the five `r271_...`, which wait for the stub `hygiene`.

The gate says less than it seems:

- [ ] The next open work: a gate for the ceiling of `debug`, R-014, in the words the designer agreed to on 2026-12-31:
  "The ceiling of 2.0 times C for `debug` holds for each program. The six above it are reported without failing the
  gate, each with its measured value, which may only fall; the other 13 are held at 2.0 at once." Nothing measures it
  today: `benches/runtime_release` counts instructions and holds no program to a number, and no step of `cargo xtask ci
  full` runs it. It takes the wall time of each program against its C twin at `-O0` on the reference machine, and a row
  in `benches/budgets.toml` for each of the six, whose first values are measured there on a quiet machine.
- [ ] `cargo xtask ci full` passed on `1e31186cc` of 2026-12-30, without its clauses of wall time, `nya-sim` and the
  mutants. It, and `cargo xtask parent --tier full`, run over what landed since before the refactor goes on, so that the
  waves measure against a green base (WORKFLOW-9).
- [ ] The listed tests of the full tier hold no `passed = true` yet: the next `cargo xtask ci full` writes them, to be
  committed. Until then one of them that breaks is found by `cargo xtask parent --tier full` alone.
- [ ] A clause of wall time in a test of the fast tier is measured by no run: it runs in release alone, and such a
  target runs on the development build alone. The rest of `r140_renderer_renders_10k_...` and
  `r016_hot_reload_bench_...` is held by their marks. `r014_frontend_over_a_million_...`,
  `r032_runtime_release_fails_...` and the two `r016_watcher_...` have no mark: they fail before their clause, so they
  are open and nothing holds them until a run sees them pass. Each clause goes to a target that runs in release, or
  becomes a row of `cargo xtask bench`.
- [ ] 852 of the 3,208 golden cases pass and are held by `tests/golden/passing.txt`. The others are in no list, A19: on
  2026-12-26 1,471 reported a later phase, 498 valid ones failed, mostly for want of `std`, 257 gave another diagnostic
  and 55 were accepted and should not be. The last two groups are faults to judge (TEST-STRATEGY-1).
- [ ] Sixteen cases of P1a and P1b contradict the compiler, most by the place of an error: decide each
  (TEST-STRATEGY-4). `s15_call_by_name_does_not_join` goes, by the decision of 2026-12-26.
- [ ] The differential targets `interpret`, `hygiene`, `expansion` and `implicit_relations`, and `codegen_planted`, are
  stubs that end in "not supported", though all they compare runs today. `interpret` comes first, over the present
  generators for 100,000 seeds: it is the net under the refactor, since `cargo xtask same` cannot see a fault both
  compilers have, and A9, A10 and A80, fixed since, say that the calls hold more (GATES-4, COMPILER-SPEC-6).
- [ ] The mutation step fails from P2 on, since nobody wrote it (GATES-12).
- [ ] A row of `scaling` is lowered only in a worktree whose `git status` is clean. `scaling.harness.files` was 10540 in
  one worktree and 10580 everywhere else, likely for a stray file in its `lib/`, which the tests write into their
  simulated files.
- [ ] The count of `scaling.salsa.files` depends on the CPUs the process may use, since salsa sizes its tables by them:
  it grew by 1,220 from 1 CPU to 24 on 2026-12-31. The row, 68260, holds under `fence`, which leaves 16 on the reference
  machine, so the gate is right there, and `cargo test --test scaling` without it is red.
- [ ] About 14 tests of wall time pass without measuring what their clause says (GATES-9). The ratchet of `benches/`
  lets a row grow 21% in steps (GATES-10).
- [ ] Stages without a row of their own: `render`, and `speedup_8` for `check_ahead`, `codegen` and `load`; it is 0 for
  `parse`, `check`, `lower` and `lower_hash`. The ceilings of R-014 have no row, and `benches/compile_twins.rs` does
  not exist (GATES-11, COMPILER-SPEC-7, PS-4).
- [ ] No scan of emitted IR for `nsw`, `nuw`, `exact`, `inbounds` and `noundef` (GATES-13).
- [ ] Rules without a check: `.0` and `.1` of the project's own tuples, 578; a `match` over a tuple, 111; functions past
  100 lines, 31, of 24 before; comments of three lines and more, 616; 179 `bool` parameters; comments wider than 120
  columns, 534. `cargo xtask style` counts them in rows that only fall (STYLE-1).

Kinds that are missing, by worth:

- [ ] No generated program is ever run and its result compared, R-346: `crates/fuzz/src/model.rs` ends in "not
  supported". A typed model with a checksum of every value and a planted fault, printed as a constant, a `debug` and a
  `release` program, about 400 lines and 60 s. Three generators written for this review ran 5,700 programs and found no
  difference in scalars, structs, arrays, loops, `defer` and `switch`, so the core is sound; none draws overloads or
  generics, where A9 and A10 were (TEST-STRATEGY-2). Before wave 1.
- [ ] The generator of programs draws none of `defer`, `distinct`, `enum`, `while`, `for`, `if let`, a vector, a tuple,
  a slice or an overload, all on `master`, so no differential run sees them. Overloads and `distinct` before the
  refactor touches the resolver (BODIES-8).
- [ ] No generator draws a `b1` array, which is why BACKEND-1 was missed (BACKEND-6, BACKEND-7).
- [ ] The 40 programs of `programs`, 2,012 lines from sorts to a brainfuck interpreter, all run on 2027-01-02, nine of
  them once `nya fix` has written the new arms. They are to be goldens: they would have caught A18, A24 and A92
  (PROGRAMS).
- [ ] A metamorphic test: a program and the same one with each waiting call bound to a typed local first give one
  result. BODIES-1 and BODIES-2 fall out of it at once.
- [ ] Three more rules of that kind over the examples and the passing golden cases: CRLF for LF, one module or split
  ones, dead code added. Three bugs of the last days were of these (TEST-STRATEGY-11).
- [ ] Each `nya` block of the specs and of the book parsed, and those that are whole programs run. Five of 93 blocks of
  the specs failed on the day of this review, and three pages of the book called forms planned that run
  (COMPILER-SPEC-12, LANGUAGE-1, LANGUAGE-2).
- [ ] The 385 probe programs of `language-1` and the 341 of `messages`, kept under `.git/findings-2026-12-26/`, as an
  accept and a refuse corpus, by requirement.
- [ ] A property over edits: `nya fix` never leaves more errors than it found, and each span lies on character bounds.
- [ ] Interleaving of the thread pool, `jobs.rs`, `memory.rs`'s lanes and the interner under `shuttle`. It is planned
  for P4, while all of P0 stands on that pool (HARNESS-11). A simulated batch has one worker and one state, so no seed
  shows a fault in what a worker keeps: draw the number of workers from the seed (HARNESS-9).
- [ ] A limit on memory, a full arena slice, a child that outlives the program, a real signal inside a parallel check, a
  refused directory and a file without rights in the simulator (HARNESS-10); ThreadSanitizer over
  `nya_native`, `tests/harness` and `tests/determinism.rs`, before the wave that changes the jobs (TEST-STRATEGY-9).
- [ ] Fuzzing is wide and shallow: 20 of 31 targets run, 30 s each, with AddressSanitizer, no dictionary, no kept
  corpus, and no long run ever took place. `codegen`, `shader`, `bind` and `overload` read their input as a seed, so
  coverage leads nowhere: draw from the bytes, as `program_replay` does. A dictionary from the table of tokens and one
  night over `check` are worth more than a new target (TEST-STRATEGY-7, TEST-STRATEGY-8).
- [ ] Mutation testing never ran and its budget is 0 survivors: 200 mutants of `check/` by hand first, to know the
  number (TEST-STRATEGY-10). Coverage of lines as a command, which nobody can ask for today (TEST-STRATEGY-12).
- [ ] No test holds that a source reaches each opcode, item and primitive whose phase has landed (TEST-STRATEGY-14).
- [ ] A fuzz target for `format`, twice and equal, and one for LLVM's arena over a small slice that fills.
- [ ] Twelve golden cases that Decisions orders were never written, PS-14, and duties on the parked gate branches,
  PS-15, both named in `project-spec.md`.

### How the work itself goes

- [ ] `cargo xtask ci fast` takes a median of 1,043 s over 28 runs, 474 to 2,311: tests that are not listed 27%, the
  Neovim plugin 23%, the comparison with the parent 15%.
- [ ] The Neovim step runs `nya check` over 316 files, 300 of them the parked `lib/std`. `ci fast` takes the examples,
  `lib/language`, the fixtures and what changed, `ci full` all. It wants a dated entry, R-402 stays whole
  (WORKFLOW-4).
- [ ] A change of documents alone runs the checks, `trace` and the documentation tests and prints what it left out
  (WORKFLOW-5).
- [ ] The verdicts of the parent are kept by commit, test and hash, since the parent does not change (GATES-6). Tests
  that pass are not run twice (GATES-5). The wrappers of a gate build side by side (GATES-8).
- [ ] The hooks of the repository exist and are not installed: `cargo xtask hook install`, and a line in `ci fast` where
  they are not (WORKFLOW-8).
- [ ] 893 of 2,916 recorded merge conflicts are in PROJECT_SPEC, this file, COMPILER_SPEC and `budgets.toml`. The total
  of the line budgets is to be derived and not written in three places. The rest hangs on the question on Decisions
  (WORKFLOW-3).
- [ ] Two of three reviews fail, for the same causes: tuples, vague names, comments. The counts above in `style` show
  them to the author first; a second round is briefed with the change since the first (WORKFLOW-7).
- [ ] A third of the fixes repair a fix, most in the evaluation of counts, constants and clauses. No further point fix
  there: one design in COMPILER_SPEC first, before the check lane of wave 4 (WORKFLOW-14, and wave 0 below).
- [ ] Supply chain: 9.8 MB of generated C, `vendor/sqlcipher/generated/`, `vendor/sdl/generated/` and
  `generated/sqlite-vec.h`, are compared with no pin in `ci fast` (WORKFLOW-10). No check of advisories, licences or
  sources for 304 crates and the vendored C: `cargo-deny`, a change of `devenv.nix` and COMPILER_SPEC, Dependencies, at
  P0's exit (WORKFLOW-11).
- [ ] `nya` does not build from a tree without git, as a source download is (WORKFLOW-15). `resolver-fold-test.patch` in
  `.git/findings-2026-12-25/` is a good test that the rule on vacuous tests kept out: land it alone (WORKFLOW-18).
- [ ] `crates/cli` links the whole of `fuzz` for one hidden command (WORKFLOW-17).

### Speed and memory of the compiler

Measured on 2026-12-31, the rows of release builds and single items on 2026-12-26, all under load, so
instruction counts are the evidence and times are upper bounds. A million generated lines in 1,525 files, the median:

| what                                 | measured                                              | asked for, R-014, R-378 |
| :----------------------------------- | :---------------------------------------------------- | :---------------------- |
| `check`, 1 thread                    | 2.16 s, 463,000 lines/s, 717 MB, 23,701 instructions a line | 1,000,000 lines/s       |
| `check`, 8 and 16 threads            | 0.60 s, 0.54 s; 0.80, 0.85 GB                         | faster with each core   |
| `build` in `debug`, 1, 8, 16 threads | 3.22 s, 0.89 s, 0.76 s; 0.90 GB at 8                  | under 1 s at 8; 2 times `clang -O0`; within it, 0.55 times its instructions |
| `build release` of 73,000 lines, 32  | 1.5 to 1.7 s against 0.74 s of `clang -O2`            | 1.5 times               |
| allocator calls per 1,000 lines      | `check` 10,947, `build` 38,064                        | none per item           |
| one constant, one function of 3 lines | 62,797 and 142,699 instructions                       | about a third           |
| `nya version`                        | 11 to 12 ms, three quarters the dynamic linker over LLVM | 2 ms to a first error  |

A corpus with functions of ten lines, 85,339 in a million, where the usual one has 15,151 of 66, takes 2.19 s and 1.34
GB for a debug build at 8 threads, 0.46 million lines a second. So the minimum holds for the corpus and not for such
code.

The next optimisations, without TPDE, in an order that is the agent's. None is started, by the designer,
2027-01-02: "just write it into todo for now". "one million loc/s is just the MINIMUM" for a whole debug build at
8 cores, R-014, and beyond it "it should be as fast as possible." Each has its entry with the numbers below or in the
refactor:

1. The quadratic cases of the checker: one index for each file, by name, holder and member, ends four of them.
2. `build release` at many threads: a bound on what the module of `main` copies, for which a patch exists.
3. What each program pays for the prelude, `stage.check`, 14% more with the features of 2027-01-02. With the refactor.
4. Workers by the amount of work and by cores, since a program of 10,000 lines is slower at 16 threads than at 8.
5. Each function lowered once in a build, with the refactor; and no clock read for a trace nobody asked for.

On code whose functions are all reached, 2.19 s, `nya check` alone takes 0.92 s, so lowering, LLVM and the link, 0.24 s
of it serial, take about 1.3 s: the minimum needs less of both. What each of the five brings there is not measured. For
the check, `.git/findings-2026-12-31/performance.md` estimates 5 to 8% for one table of names for each body, 5 to 8% for
one question to salsa for each body, and 5% for declarations read in place of copied.

The four programs over 1.5 times C in `release`, the next entry, are the speed of what nya builds and a topic of their
own.

- [ ] Programs whose `release` build runs over the ceiling of 1.5 times C, R-014, measured at 3f53af152: `sum` 2.03,
  `scan` 1.78, `fibonacci` 1.77 and `collatz` 1.52.

What are our memory limits? Peaks of `nya check` and of a debug build, in MB:

| lines     | 1 thread | 8 threads  | 32 threads   |
| :-------- | :------- | :--------- | :----------- |
| 3         | 60, 84   | 97, 115    | 111, 134     |
| 10,000    | 70, 101  | 141, 200   | 302, 378     |
| 100,000   | 135, 167 | 231, 292   | 430, 552     |
| 1,000,000 | 728, 791 | 847, 912   | 1,063, 1,258 |

So 0.7 to 1.5 KB for each line over a floor, within the budget of 3 GB. Each thread also reserves, and does not use, 64
MB of stack, a block of 1 GB and a slice of 256 MiB of address space, so an empty program wants 4 to 8 GB of address
space at 32 threads. No limit stops a check before the machine does: `memory.rs` has ceilings and no stage uses one. The
server's numbers stand in the section on it.

The limits a program can meet: a source of 4 GiB; nesting of 256; 256 declarations that need each other in a row; 64
instances in one another, 128 nested arguments, 4,096 lists of arguments, 256 parts of a type; 2,048 levels of core
forms; 16 operands of a template; 10^7 rows of a `switch`; integers of 65,536 bits; types of 2^61 bytes, frames of 2^31;
10^9 steps and 1 GB for one evaluation; 255 threads. Nearly all end in an error that names them, tried with 100,000
parentheses, a 50 MB string and 5,000 imports in a row. The whole table with places is in
`.git/findings-2026-12-26/lsp-memory.md`, 2b.

- [ ] The ceiling of a `debug` program, 2.0 times the run time of C at `-O0`, R-014, is judged for each of the 19
  programs of `benches/runtime_release`, and the six that were over it on 2026-12-31 are reported with their value,
  which may only fall: `scan` 3.09, `sieve` 2.50, `sum` 2.42, `bodies` 2.07, `sort` 2.06, `collatz` 2.05. After the
  branches and checks of `-O0` changed the same day, in user cycles over C's, before, now and, in brackets, C with the
  same checks: `scan` 2.42, 1.80 (1.73); `sieve` 1.73, 1.46 (1.70); `sum` 1.56, 1.57 (1.45); `bodies` 1.97, 1.74 (1.54);
  `sort` 1.79, 1.71 (1.80); `collatz` 1.38, 0.93 (1.05). None of the 19 is over 2.0 there. Both runs were on a loaded
  machine and differ for the same code, so the quiet reference machine measures them first. In instructions `sort` 2.64,
  `primes` 2.15 and `sieve` 2.06 stay above 2.0 times C's, and what `sum` waits for is not measured.
- [ ] About a dozen of these limits stand in no spec: one table in COMPILER_SPEC, and a test that compares it with the
  constants.
- [ ] The corpus reaches 843 of 2,689 functions, where COMPILER_SPEC says all, so every number of a build on it leaves
  most code generation out. Reach them all, and add overloads, generics, attached functions and `std`. Before the
  measurement before the refactor (PERFORMANCE-11).
- [ ] A gate on growth: instructions at n and at 2n, at most 2.2 times, for each axis below. The scaling gate counts
  allocator calls, so a scan passes it (PERFORMANCE-12).
- [ ] Quadratic or worse, each with a program and its numbers. One index for each file, by name, holder and member, ends
  the first four:
  - types of one file with a member of one name, 4,000 in 2.2 s and 8,000 in 9.3 s on 2027-01-02, A13, A14, A57
    (PERFORMANCE-2);
  - calls over an overload set, worse than a square, 800 in 3.3 s and 1,600 in 22.5 s on 2027-01-02 (PERFORMANCE-3,
    RESOLUTION-8), and its declaration, quadratic in time and memory, 1 GB at 8,000 (RESOLUTION-9, SYN-13);
  - lost names, 16,000 in 2.7 s (SYN-2). Errors of one name are no square since, 8,000 in 0.1 s;
  - the fields of a struct with defaults, 4,000 in 0.7 s and 8,000 in 3.1 s on 2027-01-02 (LSP-MEM-8);
  - shadowed locals, 8,000 in 8.7 s; function literals in one body (PERFORMANCE-6, SYN-1, RESOLUTION-12);
  - a scope pattern of n names, 796 MB at 4,000 (PERFORMANCE-8);
  - a struct's defaults, checked again for each literal, 100 literals of 800 fields in 2.6 s (BODIES-4); its member
    list, copied for each access, A112 (PERFORMANCE-7);
  - nested shapes, 2 to the power of the depth, 6.5 s at 20 on 2027-01-02, A59; a large zero in `release`, 1,000
    literals in 18.6 s, A55; `pub` lines, A114; 300 nested generic calls, 15 s on a loaded machine until they are
    refused (TRIAGE-5, TRIAGE-16);
  - the check for recursion in a shader, cubic or worse, 320 functions in 5.5 s (SPIRV-BIND-9);
  - undeclared operators, A113 (SYN-6); a chain of imports (PERFORMANCE-17); a `switch` over a tuple (PERFORMANCE-18);
    the edits of `nya fix` (TOOLS-15).
- [ ] The step budget of 10^9 does not bound an evaluation, R-080, R-081: a step is one instruction however many bytes
  it copies. A loop that copies 100 MB ran past 100 s without an error, and in the server a
  hover after the edit that removes it got no answer. Recommended: an instruction that writes n bytes counts 1 + n / 64
  steps, in the spec first, since the native tier has to count alike (QUERIES-1).
- [ ] A constant that counts read is evaluated anew for each count, `constant_evaluate`: 20 counts over one constant
  of 0.3 s take 5.67 s for 0.41 s. Kept evaluations end the square chain of counts too; before constants run in
  parallel, R-015 (QUERIES-2).
- [ ] Each constant holds a copy of all it points to, `interpret/memory.rs`: 6,000 linked ones take 8.2 s and 4.4
  GB, below every budget. A pointer to a constant stays a reference and an offset; before the cache of R-017 writes the
  encoding to disk (QUERIES-3).
- [ ] A program in error may take three times as long at 8 threads as at one, or 1.8 GB for 62 MB, since what met a
  circle is asked again in an empty database, `check_ahead.rs`. After the entry on counts (QUERIES-4). An evaluation
  takes half more than its budget of 1 GB, as its registers double (QUERIES-6). An edit copies the precedence of every
  file (QUERIES-8).
- [ ] `build release` misses its ceiling at 32 threads: the module of `main` takes a copy of every small function it
  calls, one job of 0.9 s in a build of 1.06 s (PERFORMANCE-5). R-069 says which functions a module copies, so a bound
  is a change of COMPILER_SPEC there, on a branch of its own: a part copies at most 256 functions of other modules in
  the order it reaches them and calls the rest, `part_reach` in `codegen_llvm/sharing.rs`, and `debug` and `dev`, which
  copy `std` alone, have no bound. Tried on 72,520 lines at 16 threads: the longest job falls from 765 ms to under 111,
  the build from 988 to 750 ms, and the program runs 1.8% fewer instructions. The patch is
  `.git/findings-2026-12-31/performance/copies-bounded-per-part.patch`. That `main` calls everything, which is harsher
  than a real program.
- [ ] Two local steps that end most allocator calls now, wave 1: `function_substitute` gives back a borrow where there
  are no arguments, `check/generics.rs`; symbols written into one buffer, `check/input.rs` (PERFORMANCE-1).
- [ ] A build of 3,000 files with 63,000 small functions, 135,000 lines, takes 1.07 GB, six times the memory a line of
  the large corpus. A row in `benches/budgets.toml` for many instances (BACKEND-5). Its main thread walks all instances
  once for each file, `file_instances` (BACKEND-2).
- [ ] A vector goes through memory lane by lane in `debug`: `v.wzyx` is 18 instructions, `f32x4x4 * f32x4x4` 237 lines.
  Rows `lane_get`, `lane_set`, `splat` and `shuffle` in the opcode table, R-045, after the refactor and before P10
  (BACKEND-4).
- [ ] All 32 threads are slower than 8 and take up to four times the memory for a small program: workers by the amount
  of work and by cores (PERFORMANCE-14). The serial walk is 94 ms of 1,027 at 8 threads (PERFORMANCE-16).
- [ ] Each function is lowered twice in a build: wave 5 (PERFORMANCE-10).
- [ ] Tracing reads the clock for each event in every run, 4 to 8% (PERFORMANCE-15, HARNESS-19). `-compiler_trace` takes
  2.2 GB where the run takes 0.5, for a tree of JSON (HARNESS-7).
- [ ] R-378's clause on SIMD is planned in no wave: `crates/frontend/src/blocks.rs` in wave 1, the syntax lane
  (COMPILER-SPEC-4). The resolver's new lists stand in no lane either: `GivenTypes`, `Fit.arguments`, the maps of
  `FitChooser` (BODIES-7, RESOLUTION-14). Two scratch systems of one name end in wave 4 (PERFORMANCE-21).
- [ ] Not measured yet: the edit path of R-016, hot reload, and page faults, which take a quarter of a check of 200,000
  lines without huge pages.

### Style, structure and what to streamline

- [ ] Line budgets: `harness`, queries and `type_checker` stand near their limit at P0 with most of their phases ahead,
  and `linking`, which gave the room so far, is down from 7,701 to 4,327 lines. The total is right and the split is
  wrong. An agent may move room and raise a row by 2%, COMPILER_SPEC, Line budgets (COMPILER-SPEC-1).
- [ ] One table in place of several copies: `TrapKind`, `Operation` and `Opcode`, `Scalar` and its class, the constants,
  the diagnostic codes, the assignment operators, the tree's declarations. 132 JSON inserts by hand become one derived
  writer. A salsa query is declared in four places. Together about 1,300 lines less (STYLE-6 to 8, SYN-17).
- [ ] The pipeline cannot be seen in `cli/src/lib.rs`, `check` and `build` (STYLE-5); in `check/signatures.rs`,
  `signature_copy_read` of 293 lines, which folds twice (STYLE-4); in `check/uses.rs`, which opens with 250 lines of a
  memory pool (RESOLUTION-15); in `check/input.rs`, nine jobs in 1,100 lines (BODIES-12); in `sim.rs`, four files in one
  of 3,074 lines (HARNESS-18); in `object_emit`, ten steps in 128 lines. 66 of 123 large files have no numbered header.
- [ ] Two paths decide one operator, `binary_values_check` and `operator_use`: the resolver alone, with a table for
  scalars in front of it (BODIES-13, RESOLUTION-16).
- [ ] Which circle is reported follows from the order of the declarations, and three mechanisms answer one circle. Find
  all circles from the syntax first and report from there alone (COMPILER-SPEC-11, To try).
- [ ] `ir.rs` holds the types, the builder, the verifier, the hash and the dump in 4,222 lines: the verifier and the
  dump become files of their own (BACKEND-10).
- [ ] `database.rs`, 5,554 lines: the assembly of diagnostics and the edit path become modules, with the refactor's step
  for `file_syntax`; `Loader::refresh`, 145 lines, one function for each step (QUERIES-9, A66). Five queries with a
  `cycle_result` do not give up a circle met beside other threads, where COMPILER_SPEC says all do: one helper
  (QUERIES-7).
- [ ] Dead or for tests alone: `Opcode::is_float_binary`, `context_hook_set` with its abort (HARNESS-17), three tables
  for each command (STYLE-10 to 14).
- [ ] 534 comment lines are wider than 120 columns, `database.rs` with the most (SYN-19).

### The reviews of 2026-12-31

`.git/findings-2026-12-31/` holds them, with a place and a proposal for each finding: `review-file-tree.md` with 14,
`review-comments.md` with 53 untrue comments and eight patterns, and `review-code-aesthetics.md` with 14. What an entry
above already names is not repeated here. The number after a file's name is the finding's.

The file tree, `review-file-tree.md`:

- [ ] `crates/fuzz` becomes `crates/testing`, over 140 files outside it, once the open branches have landed: it holds
  the test library of the workspace. First `corpus_write` leaves `crates/cli` for `cargo xtask`, and `fuzz::fuzz`, the
  byte mutator, becomes `mutate.rs` (8, and WORKFLOW-17).
- [ ] The same split as `tests/frontend/check.rs` for `tests/backend/codegen_llvm.rs`, `tests/cli/commands.rs`,
  `tests/backend/lower.rs`, `tests/simulation/main.rs`, and `tests/frontend/resolve.rs`, which mirrors no source (1).
- [ ] The checker takes its record types from `query.rs`, which stands above it, and `loader.rs` its `Location`:
  `check/recorded_names.rs` and `diagnostic.rs` hold them (2).
- [ ] `syntax.rs` is four stages in 7,600 lines, and `stage.lex` and `stage.parse` name the same sources (5).
- [ ] What tests and benches share gets a place of its own, `tests/support/` and `benches/support/` (7), and
  `benches/compile_frontend.rs`, which benches the whole compiler, becomes `benches/stages.rs` (10).
- [ ] The editor's four files go below `editor/`, and `check_ahead.rs`, `check_lowered.rs` and `constant_order.rs` to
  what they are part of (11). `language_server.rs`, 4,673 lines, splits along its sections (12).
- [ ] `.gitattributes` for generated and vendored files (13).
- [ ] Names: `lang.rs`, `laws.rs`, `cli/src/queries.rs`, `fuzz/src/port.rs`, `kept.rs`, `tests/c_abi/` (14), xtask's
  `counts.rs`, and its `compiler_cache.rs`, a program, below `src/bin/`, which compiles the devenv once more (3).
- [ ] The specs against the tree: the map does not say which test files wait for a source of P4 or P5, COMPILER_SPEC
  says one file a stage where some have a directory, and "coverage, not written yet" in the map is state.

The comments, `review-comments.md`:

- [ ] Patterns, section 2: the plan in the code, "week 4" and "of P1a", with a check that a phase in a comment stands
  beside its `not_supported`; "`x`'s body" on its own; comments that repeat the name; a struct's fields told in one
  paragraph above it; several rules in one sentence; the specs' own words, such as "circle" beside "cycle"; an R-id
  that hides its subject. `cargo xtask style` could count comment lines over 120 columns.
- [ ] 24 stages have a header in prose where AGENTS.md asks for numbered steps, `lower.rs` first (section 3).
- [ ] Four limits do not say where they come from (section 4), and four names need a comment to be read (section 5).

The code, `review-code-aesthetics.md`:

- [ ] Before wave 3: accessors in place of some 530 slot numbers (1), and `IndexRange` in place of `[u32; 2]` (9).
- [ ] With the lanes of the refactor: names for the tuples of `codegen_spirv/body.rs` (3), the dense functions, with
  `sizes_checked` and `body_layout` first (4), the methods of `Database` made by the macro of the queries (6), and one
  type for "reported elsewhere" (7).
- [ ] Between the open branches and wave 1, one crate a commit, each with `cargo xtask same --quick`: the helpers that
  stand several times (10), `CheckedBody::reported_elsewhere` (7), `member_declared` and `name_declared` (8), the
  booleans of `Named::find` and `pointer_to` (5), the diagnostics that the parser takes back (12), the sweeps of
  `filter(|_|`, `for_each` on an option and `match` on a `bool` (4), and a struct for what `check_run` returns (13).
- [ ] The three copies of "the declaration under the copy's root" do not agree: the one in `precedence.rs` does not ask
  for the node's kind. No program is known that shows it (10).
- [ ] `cargo xtask style` counts neither functions named by one word nor slot numbers nor `as usize`, and misses a
  struct of 40 fields that every method writes.

### The reviews of 2027-01-02

Ten readers, by the designer: "run 5 agents across the codebase to review spec and style coherence" and "run another 5
to judge archtiecture/api decisions with the goal of cleaning up and reducing complexity". "all of this is read only and
goes into the TODO.md", so nothing of it is started. The reports, with places, designs and what was judged right, are in
`.git/findings-2027-01-02/review/`. An id names the finding there. Line counts marked "about" are estimates.

Coherence, the language's spec against the front end, `coherence-language.md`, 21 findings:

- [ ] A `,` in place of the `;` in a struct, enum or union: the edit inserts where R-141 replaces, and writes
  `a: u32;, b: u32` (LANGUAGE-1).
- [ ] Marks: an unknown one is `N0013` before a declaration and `N0008` before a field, R-073 wants `N0008`; the errors
  start after the `@` or `#`, R-143; a misplaced `@single` is told as unknown (LANGUAGE-2 to 4).
- [ ] Messages that name the wrong thing: `while` told as a `loop`, R-272; `"ab"[0]` marked at the string and not at the
  `[`, R-143; a write to a `let` helped as if it were a parameter (LANGUAGE-5 to 7).
- [ ] An unknown value or variant has three codes and four wordings by how it is written: `N0020` in all (LANGUAGE-8).
- [ ] A union takes `const U.x` beside its variant `x`, and the constant wins. Questions, 6 (LANGUAGE-9).
- [ ] `ITEMS` in `lang.rs` against COMPILER_SPEC's table: five rows missing, five contracts out of date, which `N0014`
  prints; R-401's list lacks `string_switch` and `c_longdouble`; `FAMILIES` lacks `shader.`; R-258's list lacks `c_fn`
  and `PRECEDENCE` (LANGUAGE-10 to 13).
- [ ] In no requirement: `size_hint` of a walk, which `std/iter` finds by name; four limits that end in an error, 256
  declarations in a row, 256 levels of nesting, 16 operands of a template, 256 parts of a type (LANGUAGE-14, 15).
- [ ] Small: six comments cite a wrong requirement; two codes for a path of two meanings; `N0033` has two meanings; a
  message of the loader names too few folders (LANGUAGE-16 to 21).

Coherence, the compiler's spec against crates and tools, `coherence-compiler.md`, 20 findings:

- [ ] `nya develop cc` is described as standing in both specs, and the command answers with a usage error: a phase, and
  `not supported yet` until then (COMPILER-1).
- [ ] The P2 gate test of the mutants searches `ci.rs` for a call that does not exist, so a right step would fail it
  (COMPILER-2, beside GATES-12).
- [ ] Text that describes what the code does not have: the query `file_syntax`, one binary with the counting allocator
  where two have it, a second description of the target table, `FxHashMap` in the stages (COMPILER-5 to 7, 9).
- [ ] The steps of `cargo xtask ci fast` in PROJECT_SPEC lack five that run (COMPILER-8).
- [ ] `jobs::map` and `batch_run` are each called the one way to run work (COMPILER-10).
- [ ] Two commands list the commands, `commands` and `help` (COMPILER-11). Smaller gaps of lists: COMPILER-12 to 20.

Coherence, the style of the Rust code, `coherence-rust.md`, 20 findings, each rule with its share and its model file:

- [ ] `shaders_generate` drops the record of a crash that its comment sends through the funnel (RUST-2).
- [ ] "Not supported yet" in seven wordings at nine places, one of them a diagnostic: one function (RUST-3, DRIVER-1).
- [ ] 19 of 71 numbered headers list functions in another order than the file, `jobs.rs` and `trace.rs` first (RUST-4).
- [ ] One order of parameters: `from, to`, with the result last; a swapped pair compiles today (RUST-5).
- [ ] Ids with types in `format.rs` and the back end, where 1,062 parameters are a bare `u32` (RUST-6).
- [ ] 66 types for errors with 20 endings, and `Result<_, String>` in `rename.rs` and the SPIR-V writer: three endings,
  each with a meaning (RUST-7, 8).
- [ ] Values written twice in the product: exit codes, `"build.nl"`, `"nl"`, the trap's status, the operators of
  comparison (RUST-9, 10). `jobs::lock` is passed by 11 times (RUST-11).
- [ ] One rule for `db` and `database`; `cycle` in place of `circle`; `region_open` in both lowerings (RUST-12, 13, 15).
- [ ] The order of a file, where `l-style` and AGENTS.md differ. Questions, 7 (RUST-14). Small: RUST-16 to 20.
- [ ] `cargo xtask style` could count seven more rules, exactly and cheaply: the order of a numbered header, tuple
  matches, slot numbers, constants and types defined twice, equal bodies, neighbours of one type, the width of banners.

Architecture, how a program moves through the compiler, `architecture-driver.md`, 10 proposals, in their order:

- [ ] A form of a later phase becomes a diagnostic with a phase. 177 panics stand for it today, and 300 lines beside
  them recover place and order; about 40 replace those. Ends PROGRAMS-7 and QUERIES-5. Before wave 3. Questions, 8
  (DRIVER-1).
- [ ] One list of what a check asks, as data, where it stands four times with seven functions that check a file and five
  sorts of its diagnostics: 290 lines to about 150 (DRIVER-2).
- [ ] The dumps of the driver in a module behind one table of stages, the concrete form of STYLE-5 (DRIVER-6).
- [ ] The loader keeps the paths it asked for, and the server asks it, in place of its own copy of the loader's rules:
  about 75 lines to 35. In place of S9 and S18 of the server's plan (DRIVER-4).
- [ ] Salsa stays. Five queries over a file's own names become one; nine with one caller are counted first (DRIVER-5).
- [ ] What never changes is given to `Database::new`, as one `Toolchain` (DRIVER-3); `apply_edit` loses a list and a
  scan that no product code needs, which COMPILER_SPEC, Salsa, states otherwise (DRIVER-7).
- [ ] Circles from the syntax alone end the second database, about 150 lines; a trial (DRIVER-8, COMPILER-SPEC-11).
- [ ] 382 `pub` items are named by nobody outside their crate: `pub(crate)`, after the files have moved, so that the
  compiler reports what is dead (DRIVER-9). Small: DRIVER-10.

Architecture, harness, tests and tools, `architecture-tooling.md`, 10 proposals:

- [ ] `cargo xtask lines` counts the tokens of `syn`: 448 lines to about 70 (TOOLING-2).
- [ ] Fuzz targets as one table and one binary, about 450 lines to 70, its memory measured first; with the move to
  `crates/testing` (TOOLING-4).
- [ ] Budgets in `budgets.toml` alone: COMPILER_SPEC repeats 24 rows, of which one has drifted (TOOLING-5, COMPILER-14).
- [ ] Machinery with one user or none: `slow_while_open`, `slow_passing`, the shuttle step, about 200 lines (TOOLING-6).
- [ ] Helpers that stand in `xtask` and in `tests/`: the parser of golden cases, `glob_matches`, `test_mirror`
  (TOOLING-10). Versions of tools from `devenv.nix` (TOOLING-7), one JSON form of an event, with HARNESS-7 (TOOLING-8),
  `sim.rs` without what no product code reaches, with HARNESS-17 (TOOLING-9).
- [ ] What `cargo xtask ci fast` runs: Questions, 9 (TOOLING-3).

Coherence, the specs against each other, `coherence-specs.md`, 38 findings. SPECS-19 is mended:

- [ ] R-014 lets any dated decision raise the gate of 1 s, beside the designer's minimum. Questions, 15 (SPECS-1).
- [ ] `riscv32-none` of R-012 is unknown to R-232's `build.Arch`, tried, `N0020`, to R-180's `@interrupt` and to
  `build.TARGETS` (SPECS-2).
- [ ] Rules that two places state differently: the limit of nested instances, an error and no later phase; the type of a
  constant in a `.ni`, R-086 and R-304; what a step is, R-345 and R-080; the target that the server checks for, R-081,
  where the entry of this file has the old rule; the ceiling of `debug`, 13 programs held and six reported, which P0's
  exit does not say; `fast` before each landing and not each commit; the fields of `String` and `size_t` on 32 bits
  (SPECS-3 to 9, 17).
- [ ] `cargo xtask ci full` "stays under 15 minutes", which it misses. Questions, 15 (SPECS-12).
- [ ] About 60 entries of Decisions were reversed without their `Since` clause; the report lists the pairs. One pass,
  each pair read first, since few were read twice, then a check in `cargo xtask documents` (SPECS-20).
- [ ] The book's "whole" copy of `if` is not the prelude's; one example stands twice and differs (SPECS-15, 16). The
  rest, references and stale words: SPECS-10, 11, 13, 14, 18, 21 to 38.

Coherence, the style of tests, tools and nya code, `coherence-around.md`, 41 findings:

- [ ] The old literal form stands on 1,032 lines of `tests/golden/language.md` and about 796 of the Rust tests; 912 of
  its 3,207 cases are not as `nya format` writes them. Questions, 10 (AROUND-1, 2).
- [ ] The test of the format covers `std`, `language` and `examples` alone: 7 of 23 programs of
  `benches/runtime_release` and files of `tests/semantics` and `tests/shipped` are unformatted (AROUND-3).
- [ ] 62 tests named by an R-id are not listed, so they do not count for their requirement (AROUND-4).
- [ ] Stale commands: the gate's old script in four places of `tests/`; the editor's plugin falls back to
  `target/debug/nya` (AROUND-5, 6, 20).
- [ ] Helpers of tests written again: a run of `nya` with its events 74 times, a client of the language server 8 times,
  13 file systems, `NYA_BIN` 16 times, positions that count from 0 or from 1. `tests/process.rs` says that all start
  programs through it, and six targets do not (AROUND-9 to 15, 18). Bound by Questions, 5.
- [ ] Names of tests follow three schemes, and some name a phase or a week (AROUND-16, 17). In `xtask` seven helpers
  stand twice and errors have two types (AROUND-21, 22). Small: AROUND-7, 8, 19, 23 to 31.
- [ ] `lib/`, which waits: 23 `let _ := call;`, an error by R-064; names that differ for one thing, Questions, 11; the
  rest in the report (AROUND-32 to 41).

Architecture, the checker, `architecture-checker.md`, 8 proposals. A value without a type has two vocabularies,
`Operand` and `Argument`, and many operators are decided twice; most special cases of 2026-12-31 stand on those seams.
Lexer, parser, expansion, the interpreter, `shaders.rs`, `input.rs`, `clauses.rs`, `c_interop.rs` and the mechanism of
patterns were not judged. In the report's order:

- [ ] One listing of a row's operands, where three stand, about 135 lines less (CHECKER-7); one answer to whether a
  literal fits a type, where two differ (CHECKER-5); small duplicates (CHECKER-8).
- [ ] A signature that waits for a phase as data, `SignatureKind::Waits`, against the 24% of the instructions of
  `hello_engine` that go into caught panics; the gain is not measured. It keeps the panics that DRIVER-1 ends, so one of
  the two is built: Questions, 8 (CHECKER-6).
- [ ] One signature kind and one index for attached functions and operators: about 100 lines and a query for each file
  less, and likely the refused operator on a generic type (CHECKER-3).
- [ ] An operator is decided once, and the answer carries what to build: 632 lines to about 350. Goes further than the
  refactor's step for the entries (CHECKER-2).
- [ ] One row for a value without a type, folded once: 461 lines to about 240, in place of a memo; after wave 3
  (CHECKER-1).
- [ ] One rule for `noreturn`: it passes to every type, has no default and brings no owner. Aims at the first entry of
  Correct programs refused, and is to be tried on the programs in `noreturn-operands/` (CHECKER-4). Questions, 12.

Architecture, lowering and code generation, `architecture-backend.md`, 8 proposals. Their ids are the report's own and
not the `BACKEND-n` of other entries here. In the report's order:

- [ ] `debug` copies no function of `std` into other parts, since nothing inlines there: one walk over the whole program
  and one wait less, for about 5 lines; the run time at `-O0` is to be measured (1).
- [ ] A symbol carries its signature, in place of a guess from its calls that is repaired later and can fail on `wasm64`
  (2), with constant data as rows in place of bytes that are parsed again (6).
- [ ] Each worker keeps clang open, if the memory of its context allows (4).
- [ ] One lowering, into parts cut before it: the serial second one, 66 to 98 ms at a million lines, goes, and so do
  `modules_join` and `symbols_rewrite` of wave 5's plan, which this departs from (3).
- [ ] The builder leaves the facts of a function in a row, in place of scans (5); predicates of opcodes as a column (7);
  what tests alone use (8).
- [ ] R-347 has the verifier in debug and fuzz builds alone, PROJECT_SPEC in every build, as the code does: R-347's text
  follows, and the verifier's share is measured. lld in the process and inkwell: Questions, 13.

Architecture, the language, the library and the command, `architecture-language-api.md`, 8 proposals:

- [ ] Seven engine modules are `x.nl` beside `x/`, an error by R-021 that PROJECT_SPEC allows: seven moves to
  `x/index.nl`, and no import changes (LANGUAGE-API-7, AROUND-33).
- [ ] `meta.size_of` and `align_of` in place of 33 `type_info(T).size` and `.alignment` (LANGUAGE-API-8).
- [ ] The category theory leaves `std/types` for a module of its own, so that 1,200 lines stay out of the path of each
  program once `language/core` imports `std/types` for `widen` (LANGUAGE-API-6).
- [ ] Five changes of the language that end a mechanism: Questions, 14 (LANGUAGE-API-1 to 5).

### The specs

What did not match was corrected on 2026-12-26, PROJECT_SPEC, Decisions. What is left:

- [ ] A session starts with 83,000 tokens of reading before a line of code, and "reads that file whole" means 302,000
  for PROJECT_SPEC, of which 247,000 are its log. The rule asks for less since
  2026-12-26, and the log moves out, Accepted on 2026-12-26 (WORKFLOW-2, PS-1).
- [ ] Requirements too large to tick: 32 of the first 147 pass 500 words, R-240 has 1,451, and many span up to six
  phases, so 5 are ticked where over 60 hold. Clauses with letters, `R-121a`, each with one phase and its tests, split
  when a phase starts and without a word changed (LANGUAGE-1-15).
- [ ] The phases' table cannot be read (PS-9); the paragraph Development neither (PS-10); the log is not in the order of
  its days (PS-18); the commands of weeks 2 to 4 were never admitted (PS-8).
- [ ] COMPILER_SPEC holds a table of what stands today, which is this file's to hold, twelve raises of line budgets and
  39 paths of the design repository: 500 lines less (COMPILER-SPEC-13).
- [ ] The library's requirements, 700 lines of LANGUAGE_SPEC, could stand in a file of their own (LANGUAGE-2-13).
- [ ] `lib/` names intrinsics that COMPILER_SPEC's table does not list: `build.target_of`, `build.usage_fail`,
  `testing.bounded`; the test that holds both equal is not written (COMPILER-SPEC-8).
- [ ] The disallowed lists miss `var_os`, `vars_os`, `args_os`, `stdin`, `available_parallelism`, `spawn_scoped`,
  `symlink` and the sockets of `std::net`. No code uses one beyond the traits today. COMPILER_SPEC and `.clippy.toml` in
  one change (HARNESS, edit 5).
- [ ] Cannot be tested or built as written: R-323's mutation through `meta.body`, which nothing turns back into code,
  P9; R-321's replay of every test, P7; R-243's example, which its own text refuses, P5; `nya watch release`, P4; R-041
  says what a `@link_sized` struct may not do and never what makes one, P9; a rerun of `main`, R-029, says nothing of
  defers, threads, locks and files the old one held, P10 (LANGUAGE-2-5, LANGUAGE-2-12). Each is settled by the agent in
  the spec before its phase's gate tests.
- [ ] R-326 leaves a hole: an operand taken by `*T` sees what a later operand writes, one by value does not
  (LANGUAGE-1-5).
- [ ] The book: nothing builds it or runs its programs. Chapters missing: a program of several files, functions as
  values, operators for one's own types, integers, the editor, and memory and threads of the compiler
  (COMPILER-SPEC-12).

### To try

Each settles a question that no reading settles. The first four are cheap and change the order of what follows.

- [ ] A quiet run now: check and debug build of the 843,000 lines at 1, 8 and 32 threads, before waves 3 to 5.
- [ ] `salsa.bookkeeping_ns`, which the exit criterion is to be read from and which does not exist. A check runs 10.6
  spans for each declaration where the measurement that chose salsa had 3.7 queries. Above 15%, fuse the small queries
  before views are built on them (COMPILER-SPEC-5).
- [ ] A second trial of TPDE, R-294, once it writes debug information. The first, of 2026-12-31, failed on that,
  PROJECT_SPEC, Decisions. That it compiles faster is unproven too for the IR as nya writes it, of which it refuses 94%
  of the instructions: its speed was measured with the addresses of the trap records removed. So it also needs records
  without block addresses and `!associated`, and on `aarch64` a trap that is no inline assembly. What to watch is its
  pull request 41, `github.com/tpde2/tpde/pull/41`, "Add support for debug line info", open since 2026-05-15: lines and
  no variables. A maintainer wrote there on 2026-11-18 that they "really want to have something along these lines", with
  no date.
- [ ] All circles from the syntax alone, before anything is asked: drops the second database and the order.
- [ ] One lowering that streams: lower a file, hash it, write its module, drop its IR.
- [ ] A spike of ORC with `std/hot` over two functions, before P4, which joins four absent parts.
- [ ] Shuffled declarations as a fuzz target: 1,200 programs gave the same outcome in every order. Literals beside
  generic candidates and index pairs in the oracle of `overloads.rs`.
- [ ] Each `suggested` edit parsed again and dropped when the first error does not move on: it would drop 17 of 23 and
  keep each right one that checks.
- [ ] A table of foreign spellings, and the 28% measured again.
- [ ] The memory of a build after one huge module: `nya_arena_close` gives no page back. Huge pages over the 1 GB block.
- [ ] The listed test targets of `ci fast` side by side, about 160 s in a row today; `nya` of the Neovim step built with
  `-O3`.
- [ ] A build from a clean clone on another machine. It was never done.
- [ ] `requires` clauses with thousands of entries; `converts_within`, which keeps a `false` found under an assumption,
  with two unions that name each other, in both orders; a float chain of 60,000 operands past the bound of `exact.rs`.

### The refactor: no allocation per item, flat data, all threads

Approved by the designer on 2026-12-25, PROJECT_SPEC, Decisions. The design is COMPILER_SPEC's: The memory system, What
the queries keep, Parallelism, One lowering in a build, and Gates of memory and threads. A step is ticked once it is on
`master`. A measurement is named after the wave it ends.

Rules. The waves are the order by default and no wall, but for wave 3: a lane that is done goes on with steps that touch
no border. Each step reserves its files for at most two days, and features continue in all others. At most three `cargo
xtask ci` run at once, and the agent that lands tests candidates on top of each other, since two lanes at 6% each pass
alone and fail together; it alone writes the counts of `benches/budgets.toml`. Every step passes `cargo xtask same
--parent` and keeps the seeds, fuzz targets and golden tests; one that changes what a seed draws lands alone. A visible
order gets its golden test before its map goes. A speed step may be dropped if no gate falls, a step against an
allocation never. Threads cost at most 3% at one thread, or it is a finding. A difference at 8 threads is a bug of the
step, never a flaky test.

Lanes, each with files of its own: harness, syntax, names, which owns `database.rs`, fold, check, constants, lowering,
code generation, and driver.

Wave 0, ground, in this order:

- [ ] Each lane finds its findings again, since lines have moved.
- [ ] Two rows take the square of their length in time: a struct of n fields whose types each hold a count,
  `const S1 := struct { v: u8[c1]; };`, 4.6 s at 200 in a debug build, and counts attached to a type,
  `const Counter.N1: u64 = Counter.N0;`. On 2026-12-26 both grew in a line in a release build: confirm in a debug one,
  then tick.
- [ ] Types whose instances double at each level and end, R-311: 30 of `const A0 := struct(T: type) { l: A1(?T); r:
  A1(*T); };` do not finish, as each layout is asked for alone. A bound for what one type leads to, as calls have.
- [ ] Several threads that meet one long row of counts, more than eight evaluations deep, may evaluate parts of it
  beside each other: 47,000 calls to the allocator more for 400 counts on 8 threads in one run of six, 60 percent. Each
  keeps what it found for all, and what a row needs has to wait, but one that waits for another may be waited for
  through salsa. The axis `nested_counts` runs on one worker until then, R-378.
- [ ] A suspected crash, with its failing test first: the case that stood at `check/scopes.rs:310` on 2026-12-25 and has
  moved since. The other one, `shape_requirement`, has its `cycle_result`.
- [ ] The gates with today's numbers, the counting allocator and the bench rows that are missing.
  - `cargo xtask same --parent master` ran whole on 2026-12-25 over the compiler itself, 5525 programs in 6,157 s,
    without a difference. No program with C libraries was compared, since `cargo xtask archives` had not run. A run
    against a compiler change is still to come, with the first step of the refactor.
  - The scaling gate stands. Open of it: LLVM's own calls, which no Rust allocator sees, as the row `scaling.llvm`, by
    DHAT until LLVM's arena lands; the calls of `gpu.spirv` through a build, whose axis calls the library until P10; and
    the axis of requests, which one session thread serves.
  - Two calls to the allocator for each edit that evaluates a program's constants, which came with the ends of a long
    row of constants: `InstanceNumbers::number_add` fills `page_starts` and `numbers`, and `ConstantEvaluator::new`
    makes `states`, `crates/frontend/src/constant_order.rs`. They end with wave 4, once these lists are scratch
    columns.
- [ ] The corpus reaches every function, see Speed and memory, and then: measure, before the refactor.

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
- [x] The spike of LLVM's arena, `r378_build_is_byte_equal_with_llvm_arena_on_off_protected_and_without_teardown`. One
  kept state has no known way out: LLVM's two pass timer groups, which are made before the first arena opens.
- [ ] A `cycle_result` for `variant_order`, if a cycle is found that its head is met at: the cycle tests of eight real
  threads over a union and an enum pass without one.
- [ ] Measure: after wave 1.

Wave 2, threads, in this order:

- [x] `batch_run`, with the bound for the calls that do not grow. Open of it:
  - `salsa_calls_per_handle_max` lets one salsa call per item pass that only several threads make: the axes hold 200 and
    400 items, the bound 588 calls. Either the growth from n to 2n is held at several threads, or the axes grow. The
    axis `context_fields` makes such a call, 393 more for 400 structs on 8 threads, since `constant_value` is asked of a
    declaration before `template` there and its table of memos grows once more, so it holds 100 and 200.
    The commit before `context` adds as many: 329 to 423 calls at 200 items, 414 to 604 at 400 and 844 to 970 at 800,
    over 8 runs. That bound and `check_calls_per_worker_max` are measured maxima with a margin, so chance can fail them.
- [ ] Borrowed answers, and cache hits counted for each handle. Measure.
- [ ] The run ahead over declarations, instances, constants and names, with the serial walk before the first report. It
  stands but for the names used of outlined files, step 1 of Checking on all threads, which one thread still finds.
- [x] The reports of the files in parallel, with the serial fold of a file's declarations. Open of it: the test that
  they overlap compares the times of a trace and tries 20 times, where Gates of memory and threads asks for a meeting
  point, and the constants of a level are not in its list.
- [ ] Lowering in ranges, and beside it one lowering job for each file. The ranges of a check stand, those of a build do
  not.
- [ ] What the threads cost in memory, measured 2026-12-25 at 32 threads against one thread before them: 513 for 487 MB
  over 73,000 lines, 406 for 225 MB over 10,000 constants, 111 for 87 MB for an empty program. On 2026-12-26: 430 for
  135 MB over 100,000 lines, 302 for 70 over 10,000. Fewer threads for a small program.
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
- [ ] The arena tried around `nya_c_abi_classify`, and the pages the language server gives back when idle, by the
  seeded long session. Its database needs no renewal: 2,000 edits do not grow it.
- [ ] Measure: after wave 6. Every gate test of R-378 passes and P0's exit no longer waits for them.

At each measurement: the time at one thread, for work and allocations, the ratio of one thread to n within one commit,
for the threads, and their product, on an idle machine with pinned cores, ten runs. The numbers of 2026-12-24 are of
another tree on a loaded machine: they are quoted, never subtracted from.

Only a measurement can settle: whether the 802,000 allocator calls counted for lowering are one lowering or both; LLVM's
share of its 1,121,000; the 64 items of a range; whether the counts of shared answers are still felt once answers are
borrowed; and whether copying the target machine's image beats making a new one.

Left as it is and to be reported apart, since changing it changes behaviour: a receiver checked twice, duplicate rows of
callees, and what `elements_make` does. What `bits_make` does was a crash, see Bugs.

Open points that later work must settle:

- R-015's gate test `r015_only_the_link_waits_on_the_whole_program`, P4, does not fit a list of ten waits. It needs
  another content, holding the list of Parallelism, and another name.
- The machine code cache of P4 needs each function's hash in a build. Either the one lowering gives it, or
  `function_code` is asked, which would lower twice; R-017 and R-381 are to say which.
- Salsa's exit criterion first fuses `body_check` into `function_code` for `nya build`, but a build no longer asks
  `function_code`. COMPILER_SPEC, Salsa, with a fence around it, needs another first step.
- How a unit of `release` reaches ThinLTO without IR that outlives its part of LLVM's arena is open, P10.
- The peak of IR memory in a build has no budget: all functions' IR lives at once, 131 MB of instructions at a million
  lines, the other columns not measured. The measurement after wave 5 sets the row.

The ceilings of R-014 are judged for each program by wall time on the reference machine; instruction counts only help to
find the cause.

### Open work: compiler

What stood here before the review of 2026-12-26, corrected where the review found it stale. A line that Bugs, Error
messages, Tests or Speed has too is worked on from there.

From the sweep of 2027-01-02, four lists over the whole language:

- [ ] Forms told as a mistake of the program, where the truth is "not supported yet" with a phase. Each was seen with
  `nya check` at `d92f83f32`, and Error messages has the one table from form to phase that ends them. By what the user
  reads:
  - N0008, "no type", "no shape" or "no value named": `_` in `Result(T, _)` and `Result(_, E)`, R-253, R-374, and as the
    name of a dropped value, `_ = f();`, R-064; `Self` in a default of a shape, R-223; `OneOf`, R-120;
    `Hashable`, `Equatable`, `Ordered`, `Float` and the other shapes the prelude lacks, R-258; `context`, R-200; `todo`,
    `unreachable` and `unimplemented`, R-216; `#bench`, `#invariant` and `#traps`, R-167, R-135, R-207; a precedence
    group of a scope's own, R-269.
  - N0008 at a member: `u32.maximum`, `s32.minimum` and `f32.epsilon`, R-185; `f64.from_bits`, `u16.parse`, R-234;
    `Option(u64).some(6)` and `const DOT := Shape.point;`, R-118; `.or(3)` on an `Option`, R-034; `meta.in_shader`,
    `meta.fields`, `meta.same`, `meta.module` and `meta.field_pointer`.
  - N0003, a syntax error: `assert a == 1;` and `todo "text";`; `limit depth 10` behind `struct(T: type)`, while behind
    a function it says P5, R-311; an enum's value or a member named by a reserved word, `enum { if; }`, R-122; `..other`
    in a struct literal, R-280; a label on a form that a program declares, R-230.
  - N0009, a function or a literal given where a `c_fn` is wanted, R-201, and a `.{ ... }` whose type is to come from
    the function's `@implicit`, R-279. N0012, `Money(Euro)` over `distinct(T: type)`, R-033, and an operator attached to
    a generic type. N0015, `==` of tuples, arrays and options, R-110. N0017, `Option(u32).none`, R-118. N0019, a forward
    declaration, R-256. N0030, overloads that `requires` alone tells apart, R-186, and a `b8` or `String` constant
    inside another pattern, R-212.
- [ ] Forms whose phase in the code is not the one of the Plan, which is right. Each is a `not_supported` or
  `value_waits` with a wrong name:
  - Nested patterns of a variant in the interpreter say P6, `interpret/bytecode.rs:2241`; the Plan has R-212 there at
    P5.
  - A distinct type that meets a shape says P2, `check/shapes.rs:152`, R-033; `type` as a value says P3, `lang.rs:1074`,
    R-074; `add_overflow`, `subtract_overflow` and `multiply_overflow` say P3, `lang.rs:1049`, R-032. All three are P5.
  - `nya build profile` says P3, `cli/commands.rs:154`; R-134 is P7.
  - `const X := 1 requires ...` says P1a, `check/signatures.rs:2297`, R-240, P5; `m.Price.twice`, an attachment that
    names its type through a scope, says P1b, `check/signatures.rs:2822`, where R-222, P2, wants it to attach nothing
    and be no error.
  - P1a stands at `check.rs:2184`, `check/control.rs:518` and `check/signatures.rs:815`, `:1013`, `:1023`, `:1029`,
    `:1756`, `:2503`, `:2652`, `:2671`, `:2888` and `:2899`, and P1b at `check/signatures.rs:2921`, `:2924` and
    `expand.rs:1974`. No program was found that reaches one: each is an internal error, or a form that gets its phase.
  - The depth limit of an expression in the interpreter, `interpret/bytecode.rs:1270`, reads as P3. It is a limit and
    wants an error of its own.
- [ ] Requirements whose listed tests all pass while their text is not met. The tests that hold the rest are missing, at
  the phase named:
  - Commands: R-009, see Left of `nya test`; R-010, no executable holds the build's metadata, P9; R-337, `nya query
    data` says "no query", and a target `none` without a `build.nl` says P5 and not the usage error; R-440, `default.nl`
    does not run and a directory is refused, P5; R-443, a directory, P5.
  - Functions and values: R-050, a forward declaration, P5, and a literal of one expression, P6; R-056, `with`, P5, and
    `defer _ = f();`, P6; R-061, the two entries on `noreturn` under Types, calls and generics and the one under Bugs;
    R-326, a field's default that calls a function is accepted and runs in the program, where the text wants a compile
    time constant; `|>`, P6, and a parameter's default, P2, have no order yet.
  - Pointers and attachments: R-047, `@synchronizes`, P9; R-283, `return p;` of a `*u32` from a function that gives
    `?u32` or `Result(u32, E)` is N0009; R-222, an operator attached to a generic type is refused, and `m.Price.twice`
    above; R-249, a type's own `(.{ _ })`, P5.
  - Literals and places: R-049, `..value`, P3; R-117, the zero of `flags(E)`, P7, of a distinct type whose clause
    refuses zero, P5, and of a `@link_sized` type, P9; R-278, a hole as an index, `values[_]`, P7, and `m[a][b] = v`
    over an index that gives an optional, whose error is to say that `m[a]` is no place.
  - Literals and symbols: R-262, `0XFF` and `1E9` check clean; R-025, the prefix `vendor:`, P5.
  - Errors: R-142, one unknown name is an error at each use, and a syntax error in a body hides its type errors, see
    Error messages.
  - Compile time and below: R-077, `std/mmio` and `asm`, P8; R-057, a constant that C defines, P8; R-315, `@c_export`,
    whose wrapper finds the thread's context already, once `lower/program.rs` gives `Symbols.context` to each module C
    enters, P8, and the slot of a started thread, P9; R-273, no executable holds debug information, so `@debug_info`
    changes nothing, P10; R-350, the yield points, P9, and the asking mode of `meta.value_broken`, P5.
  - Ticked with an open part: R-100, the five forms of a character beside a branch; R-106, the text of `f"..."` and of
    the prefixed literals, P5, and its three P0 tests in `tests/determinism.rs` carry no mark; R-230, a label on a form
    that a program declares and `unroll for:name`, P5.
- [ ] Small gaps that no entry had:
  - R-270, a scope's own `(_[_][_])` is not used at its call, N0015.
  - R-221, a space before the `[` of an index, `a [0]`, gives two N0003 and no fix.
  - R-272, `for i in n` over a `u32` says "nothing named `walk` is attached", a name the user never wrote.
  - R-012, R-288, `nya check` for `x86_64-none`, `aarch64-none` and `riscv64-none` says P5, though a check needs no
    `build.nl`; `riscv32-none` checks.
  - R-340, one `.nc` file below the directory stops `nya query references` and `symbols` with P8 and names no file.
  - R-133, a literal of an `@opaque` struct outside its scope has its error at the type and not at the field.
  - R-239, `&` of a `b1` field or element is accepted.

Left of the scope parameters, R-229, all small:

- [ ] A file of `std/` that uses a parameter of its own scope line says N0008 where the program reads it, not P5, as its
  outline has no parameters.
- [ ] The note that names the arguments an error stands under, ``in `ring(n = 4)` ``, is not in the short output, which
  writes the places an error names and none of its notes, `diagnostic.rs`, `render_short`. The same error of two scopes
  of one file reads there as one error.
- [ ] `parameter_set_by` and `item_parameter`, `check/scope_parameters.rs`, search the literal's names once for each
  argument, and `import_prefix_build` copies the arguments before it once for each parameter whose type names another:
  a scope line of many parameters costs their square.

Designer's order of 2026-12-26:

- [ ] `lib/std/meta.nl` moves into `lib/language/`, as `lib/language/meta.nl`: reflection and compile time are the
  language's own, which no program has to import. Its scope is `language`, not `std`: every `scope "std/meta"` import
  becomes `scope "language/meta"`, as the prelude is `language/core`. The `lib/std/` row of PROJECT_SPEC's library
  layout, the `language/` row of its File system structure, R-160, R-243, R-247 and the tests and tools that name the
  path change in the same commit.
- [ ] A new `lib/wrappers/` beside `lib/bindings/`: the convenient ways of what `bindings/` binds raw, written by hand
  in nya, one module per library (`scope "wrappers/sdl"`). `bindings/` stays raw and untouched. The change adds its row
  to PROJECT_SPEC's File system structure, its import rule beside R-403 and R-021, and a Decisions entry; it also
  settles what stays the engine's, since the spec says whatever wraps SDL is the engine's, P12 and P13, and `std/gpu`
  and the GPU device row of the library table (R-406) are the first overlap to decide.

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
- `.git/findings-2026-12-26/triage.md`: the state of every older finding on 2026-12-26, tried or read again. It is read
  before any of the reports below, whose own words are of the day they were written.
- `.git/findings-2026-12-24/audit.md`, the audit of `crates/`: 141 findings, A0 to A140: 39 fixed, 5 in part and 97 open
  on 2026-12-26. Run again on 2027-01-02, `todo-1`: 23 of those it tried are fixed.
- `.git/findings-2026-12-24/error-messages.md`: 59 causes of a bad error message: 4 fixed, 1 in part, 54 open.
- `.git/findings-2026-12-25/architecture.md`: 25 rules of the skills broken and 6 in conflict with the specs.
- `.git/findings-2026-12-25/code-style.md`: 22 broken, 2 in conflict.
- `.git/findings-2026-12-25/copy.md`, the texts a user reads: 9 broken, 4 in conflict.
- `.git/findings-2026-12-25/documents.md`: 11 broken, 6 in conflict. Answered by what landed.
- `.git/findings-2026-12-25/testing.md`: 23 broken, 7 in conflict.
- `.git/findings-2026-12-25/tooling.md`: 15 broken, 4 in conflict.
- `.git/findings-2026-12-25/data-oriented/`, seven reports on where the code is not data-oriented: 35 findings that no
  step of the refactor covered and 37 local ones.
- `.git/findings-2026-12-25/refactor-order.md`, the seven reports merged into the waves: 104 steps.
- `.git/findings-2026-12-25/review-project-root.md`: 6 findings, 4 of them fixed.
- `.git/findings-2026-12-25/review-threads.md`: B1 is fixed, T3 and T4 done, and T1, T2, T5 and T6 stand under Wave 2.
- `.git/findings-2026-12-25/review-simulation-2.md`: 8 findings, 7 fixed; the fifth is the entry after this list.
- `.git/findings-2026-12-25/branches.md`: the verdicts on 35 old branches.
- `.git/findings-2026-12-25/fix-calls-programs/`: 25 programs that show findings of the audit.
- `.git/findings-2027-01-02/`, the sweep of 2027-01-02: `language-1` to `language-4` judge the 337 requirements of
  LANGUAGE_SPEC by small programs, `todo-1` and `todo-2` the entries of this file, and `todo-2` has a row for each of
  the 550 files of `lib/`.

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
- At P3, a type constructor that counts a constant parameter down, `COUNT - 1`, and one whose array length is a call,
  against `is_constructor_endless`: over symbols either can look endless though it ends, and then each reader has the
  error in place of the one body that names the type. Its answer is asked again for each callee: a memo for each
  declaration.
- Tests of the faults that were given a phase: a cancelled request, P2; running out of memory, P3; a refused spawn of
  the executor and an edit that races a build, P4; a refused spawn of a runner, P8.
- `cpu_hours` of `[gate.P1a]`, `[gate.P1b]`, `[gate.P2]`, `[gate.P3]` and `[gate.P4]`: each after its first green `cargo
  xtask ci full`.
- Chromium and Firefox pinned in `devenv.nix` and COMPILER_SPEC, Dependencies, with P3's gate test of `first_light` on
  `wasm64-web`.
- The checker refuses `$s: scope`, R-051.
- `nya format` spaces a range, R-004, and has no golden case of it. A lone `}` in an f-string is an error, R-281, in
  `syntax.rs` and `lib/std/text/hole.nl`. `0XFF` and `1E9` are errors with a fix, R-262. `convert.round_nearest`, R-031.
- Symbols, R-025, R-065: the name of an instance made for a closure, and the prefix `vendor:`. A fresh clone notices
  that a tag moved, R-286.
- A golden may name its command in `<code>.command`, R-145: the three runners of `tests/diagnostics.rs` read it, and
  `N0021`, `N0027`, `N0028` and `N0029` get their goldens that way.
- `tests/frontend/meta.rs` reads `.padding_after` in place of `.padding`, R-072. `c_fn(fn(...) -> R)`, R-201: neither
  the checker nor the lowering makes a `c_fn` value of a literal without captures or of a named function.
- The inlay hint at `!` and `?`, R-036; `meta.Diagnostic.trust`, R-341; `text.holes` and `meta.parse_expression`, R-195;
  `meta.Location`'s function, R-242; `iter`'s P6 test whose `Countdown` attaches its own `walk`, R-194; a hot reload
  that waits for every thread, R-019.
- R-081 says since 2026-12-25 what `nya check` alone shows, since `nya lsp` lowers nothing; its generated test has to
  except that.
- The port table of R-190 needs its two rows in the code that reads it, and `PROBE_FILES` of `tests/fuzz/oracle.rs` P3's
  file and P5's.
- 2026-12-22, a trap inside `std` names the innermost frame outside `std`:
  `r231_removing_from_a_container_during_its_walk_traps_through_assert` still expects `lib/std/list.nl`.
- 2026-12-22, the step budget of 10^9, R-080: whether P3's tail cycle of 10^8 calls,
  `r390_tail_cycle_and_self_call_run_in_constant_stack_in_the_interpreter`, fits was not measured.
- Typed literals are written `let a := Type.{ ... }`; one line in `lib/` and some 1,800 in the tests still have the old
  form, AROUND-1.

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
- Parsing: the place of `//!`, R-122; a field's initializer, R-219; the name of a `OneOf` payload, R-120.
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
- Tests: `golden_render` with `std/` and `.read_fails`, R-145; `command_line(input, run)`;
  `BENCH_PREFIX` of `tests/checklist.rs` for `compile_<file>::<input>`; `[stage.render]`; the test of `!`'s cold path,
  R-036. The narrower of each doubled pair of P2 goes once both have run, R-003, R-014, R-309, R-346, R-381.
- The language server is to publish an open file's own errors first and the whole program's after them; today it
  publishes once for a file and check. Its tests that take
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
- Nine comments that say "TODO.md, Questions" point to nothing: two in `tests/session.rs`, and one each in
  `tests/lsp/language_server.rs`, `tests/incremental.rs`, `tests/fuzz/executors.rs`, `tests/frontend/loader.rs`,
  `tests/frontend/interpret.rs`, `tests/frontend/check/generics.rs` and `tests/cli/commands.rs`.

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

- The `SimulatedExecutor` runs each job to its end on one OS thread, so no seed shows one query waiting for another
  thread's run of it, or what a waiting thread is told when that run panics. Such a fault passed every simulated
  session. Two tests on real threads cover it, in `crates/frontend/src/database.rs` and in
  `crates/lsp/src/language_server.rs`.
- The golden case
  `s24_r014_unreached_function_still_checked` expects `N0142` where the compiler gives `N0008`. No test compares
  `lang.rs` with the specs' table of items.
- Of the codes without a golden, see Error messages, `N0002`, `N0014`, `N0022` and `N0051` wait for `golden_render` with
  `std/`.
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
- An output event ends where one read of a pipe ends, so `r063_caller_default_...`, `r031_std_convert_...` and
  `r043_std_convert_...`, which compare an event for each write, have to join its texts.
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
- A forward declaration, R-256, is `N0019`, with `pub` before it too, and its phase is P5. Pattern names: an `as` in a
  user's form or in a call that is no variant, and `.width = w`, are not judged yet.
- A reserved word as a name, `const if := 1;`, silences some of the unknown names of its file.
- The test `parse_refuses_another_value_s_fields_in_a_struct_literal` goes with `..value`, R-280. A `\` before a line
  end joins the grammar's `escape_sequence`, with a corpus case.
- A private declaration added to a file checks again every body that names one of its public ones, since a name holds
  the file's whole `DeclarationTable`: 1,002 `body_check`s for 1,000 callers. It wants a public table of its own.
- A mistake in a file of `std/` makes the check read the program twice, which no bench row measures. The defaults of
  `std/`'s structs are checked again in each pass; a query of their own ends that.
- Constants of struct, array, vector and slice type, R-070. Open: a count that calls a function and a count over compile
  time parameters, `u8[M + N]`, both P3; a `$step` named in a list for a slice, P5; independent constants in parallel,
  R-015; a `b8` constant named by a `b1` one, P2. Equal data is copied where a pointer reaches it, so `&FAR` and a
  `NEAR` that is `&FAR` differ. A constant's alignment is guessed from its size, since `interpret::Object` does not say
  it.
- The evaluation of constants, `constant_order.rs`, R-070, R-080: suspended evaluations hold an entry for each callee
  outside the byte budget, 532 MB for 10,000 constants through one function; a constant in a circle of names is
  evaluated twice; a chain of counts costs the square of its length; counts in functions' locals nest evaluations to a
  depth the program chooses, and a deep one ends the compiler. NaNs or pointers past a slice's `count` stay as they are.
- The memory that the interning walk of constants takes, a few entries for each element of an array of structs with
  floats, stands outside the byte budget of R-080.
- At P3 the bitcast of a float, for `to_bits`, `from_bits`, `infinity` and `nan` of `f32` and `f64`, is missing, and so
  is a type as an attached constant, `u8.Bits := u8`, which `lib/std/convert.nl` reads as `T.Bits`.
- `names_lost` does not tell a name bound by a pattern at file scope, P6, from one a syntax error lost, so a caller that
  evaluates before the check sees `Code::Broken` in silence. It wants a test that expects `Cause::Awaits("P6")`.
- `instance_symbol` writes a function's symbol and each callee's into every `FunctionInput` twice, a quarter of
  `[stage.constants]`.
- `minimum` and `maximum` of each number type, R-185, are missing from `core.nl`, as are `epsilon` and the others of a
  float; they stand on `wip/prelude-scalars`.
- `const L := 0755;` in error reads as no number, so `case L {` is also `N0030`.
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
  R-084, three gate tests `r084_...`. So `a + b` under a shape that grants no `+` is taken at the definition, and an arm
  that is dead in every instance is not reported, R-046.
- A function attached to no number, called on an operator over a value of `noreturn`, R-061: `(1 + { return 3;
  }).sum(1)` is `N0008`, since the operator still waits for its type, while `({ return 3; }).sum(1)` checks.
- A `switch` over a value of `noreturn`, R-060, R-061: `switch exit(1) { case 1: 2; case _: 3; }` is `N0009`, since no
  literal is a pattern of `noreturn`. What never runs needs no check of its patterns.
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
- Reflection, R-072, R-160, R-175, R-225, each a stop that names P5: `meta.tagged_in`, with the tagged declarations of a
  body, `meta.declaration`, `meta.tags`, the members of `meta.Declaration` and `meta.Diagnostic`, and a call of an
  entry's `.target`. The `arguments` of a `meta.Mark` are no field yet.
- `r175_adding_a_tagged_function_reruns_no_signature_query` counts each signature that runs after the edit and wants
  one. Four run: the function's, its tag's, which is a declaration of its own, and those of the two imports of the file,
  which run again at any edit of it, tagged or not. Either the last three run no more or the test is to count what R-175
  says.
- `meta.tagged(T)` stops with P5 in a program that names `context`, whatever `T` is: it reads the type of every tag of
  the program, and `std/context` brings files of `std` with tags of a later phase.
- `u8[meta.tagged(T).count]` stops with P3, as each call in the count of a type does, where R-175 wants its error; a
  constant that holds the count has it.
- `r225_type_info_describes_types_at_run_time_and_any_casts_only_through_the_check` reads `element.name` without taking
  the option apart and wants the name `Reading` where R-225 says `main.Reading`. The test is to follow R-225.
- `engine/event.nl` reads the fields of a `meta.Any` as options and builds one by a literal, and it and others in `lib/`
  call `meta.cast(*T, pointer)` over a bare pointer. R-225 has neither: a `meta.Any` comes from `meta.any` alone, and
  `meta.cast(T, any)` is the one form.
- Tags: `meta.tag_find` on fields and parameters, `tag_span`, a tag type's `check` and `label`; a tag on a `let`, an
  enum value or a parameter of a generic or lambda, P5. Tags of an outlined file of `std/` are checked only where it is
  read whole.
- P5, reported as such: a constant or function literal in a body that names a compile time parameter around it, R-210;
  `{x:?}`, R-209, for want of reflection.
- Instances past 64, R-311: `limit depth N` and the whole chain of instantiations in the error. A value argument that
  grows, `f(n + 1)`, needs its bound in the same change that brings it, P5: its types do not nest. The bound of a
  function's arguments, 128, follows the deepest `limit depth N` once the checker reads one.
- A receiver reached to be written keeps the reading `(_[_])` in `CheckedBody::callees`, so a function nothing calls is
  lowered. A template's operand is reached to be read, so a quote that writes it is an error, R-268.
- `b8.(OFF)` over an untyped constant is `N0011`, against R-044 and R-261. The conversions between `b1` and `b8`, R-115,
  are P2's.
- `values[index] += 1` over a type that attaches `(_[_] = _)` is P2, R-116, R-326. The way agreed: the receiver's
  address and the index go into locals, both calls read them, and a conversion stands after the read. The rows this adds
  count in `rows_extra`.
- Shifts, R-116, P5: `1 << n` takes no type from a conversion, `u64.(1 << n)` is `N0042`; a call's parameter and a
  range's other end give one; a count that shifts bits out reports P3.
- A free operator over two vectors, `(_ + _)` over `(s32x4, s32x4)`, is not seen beside the language's own, and is taken
  where an operand waits. R-045 has the vector type attach its operators, so by R-192 each such use is N0018.
- N0018 between a free and an attached or inherited operator has no help that says to attach the operator to the type.
- An array length over a wrapping operator, `u32[1 +% 2]`, R-032, is refused with "not supported yet: P3".
- The functions of `std/math` beside the operators, R-116, do not check: `div_truncate`, `div_floor`, `div_euclid`, the
  `rem_` ones, `bits`, `shl_exact` and `shift_right_arithmetic` stand in `lib/std/math/index.nl` over `T.zero`, `T.one`,
  `T.divide`, `T.remainder`, `T.shift_right` and the shape `Signed`, none of them in `language/core`. The errors of a
  signed `/`, `%`, `&` and `~` name them. `r116_math_names_every_rounding_and_its_edges` holds them, P2, and
  `r116_division_by_zero_and_a_negated_minimum_trap` waits for `s32.minimum` alone.
- `Result`, `!` and `?`, R-035, R-036, P5: `Result.(_!)` takes no `meta.caller()` and calls no `propagated`; `or` and
  `or_error`, R-034; an error union inferred as `Result(T, _)`, R-253; conversions through the parts of an array or
  struct, R-279; a `main` that returns a `Result`, which `nya check` takes and only `nya run` refuses, P6; the stopping
  path out of line; an `induced` without `requires`, R-237.
- Unions, R-118: `Shape.circle(...)` through its type reports P3 in a body; through a constant, and without a payload,
  it is told as a mistake, see Forms told as a mistake.
  `r118_union_values_are_variants_and_payload_variants_are_functions`.
- Patterns: struct and range patterns, P6, and nested patterns in the interpreter, P5. Enums: a value that needs the
  interpreter, P3; an unnamed integer of an open enum as a pattern; `E.from_value` as a function value, P6; `Hashable`,
  `Equatable` and `Ordered`, `meta.Variant`; the language server finds no declaration of an enum's value or a variant;
  enums in a `.ni` file, R-086. Tuples: a `let` pattern of a union's one variant, `b1` parts, tuples as constants,
  conversions in the interpreter, `==`, R-237.
- A struct whose field passes the largest size and takes a default is reported twice, R-142, where a literal of it is
  built: `const T1 := struct { v: u8[2305843009213693952] = .{}; };` and `let t := T1.{};` give two N0025.
- Vectors: one among an array's values, `f32[4].{ position, 1 }`, R-045, whose row lays its lanes out, P3. As part of a
  vector, `.{ position.xyz, 1 }` into an `f32x4`, it runs.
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
  where C has none, which reads P3 today.
- Two imports of one C function that disagree, R-057, are `N0045`: every import of a file read whole is compared, and of
  a binding or a file of `std/` read by its outline those the program names. It stays so, since reading each import of a
  binding would parse all of it in every check. Left: a test that reads each shipped binding whole, and R-057's text
  with its Decisions entry.
- An import that clang refuses and whose symbol no other import shares is silent in `nya check`.
- `shared_import_read` and `c_signature_lower` allocate for each import that shares its symbol, R-378.
- `shader_generate` writes the readable text of every shader, which only tests read: `rspirv`'s `disassemble` takes
  1,010,068,405 of the 1,452,333,780 instructions of the `shader` row. The module it is made from allocates a `Vec` for
  each instruction, R-378.
- The `tag` trap of R-329 for a closed enum that comes from C, P3: `FunctionBuilder::load_validated`, `lower/calls.rs`,
  checks a `b8` alone. A closed enum as the result of a C function, an enum read out of a union and an array of `b8` are
  refused as not supported, `check/c_interop.rs`; a `b8` or a closed enum behind a plain pointer is loaded unchecked.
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
- `runtime_release::sum_checked` and `::sum_wrap`, R-032, P3, and `checked_over_sum_wrap_max`.
- What R-011 asks and the shipped archives need: SDL's and raylib's archives name glibc 2.38, and a program that opens a
  window needs 2.43; the musl archive; a named error where two libraries share a symbol; `lib/bindings/sdl.inline.c`
  compiled into SDL's archive, R-304. A program linked inside the devenv finds no `libvulkan.so.1`.
- `nya bind`, R-227: the C headers of other targets, P8; clang ends the worker's stack at some 50,000 chained `else if`;
  a macro over a compound literal is skipped without a word; a callback with `va_list`. No test writes the bound structs
  back as C and compares call signatures, only layouts.

Language server:

- In a generic body, so in most of `std/`: every hint, a local's type on hover, fields after `value.`. P5.
- `r437_patterns_and_loops_show_the_types_of_their_names`: the hint of a `for`'s variable, P5's member calls.
  `r437_an_argument_written_with_its_name_has_no_hint` goes, since R-063 has no named arguments. A hover on an
  expansion, R-272, P5.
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
- A request that the machine has no memory for is answered under `null`, and its client waits for its id for good, where
  the id stands behind its parameters or past the first 4 KiB, `frame_skip` in `language_server.rs`.
- While the machine refuses a program its memory each message loads or checks that program once more, a hover too, and
  waits for its load: nothing waits longer after each refusal, `RefusalFlag` in `language_server.rs`.
- The sessions that are refused memory, `lsp_refused_session_judge`, run each message's jobs to their end before the
  next one, since the harness seeds no order of messages and jobs on several threads. One unit test holds a job over
  the next message.
- A mistake of a name of `std` that is left standing until the next edit, `std_may_mistake`: `std/crypto/rsa.nl` imports
  `scope "tomcrypt"`, the project has a `tomcrypt.nl` of its own, and one edit of it turns `rsa_key` from a struct into
  `3` and drops the last use of `LoadedKey`: `nya lsp` shows N0017 in `rsa.nl`, a cold `nya check` nothing. The flag of
  `scope_paths_build` is to stand also where a file of `std` or `language` imports one that is not the toolchain's.
- Where the text of an open document is itself refused its memory at every message, its path stays in `changes_left`,
  and each message begins a revision in every program that holds it, `has_new_version` in `programs_update`: their
  requests end with "the document changed". To leave out the paths that `read_again` was refused once more closes it.
- `document_skip` removes the `Checked` of a file without a look at its URI: an imported file whose skipped `didOpen`
  spells the URI another way keeps its old diagnostics under the first spelling.
- `revision_begin` for a program that was refused memory waits for its handles, so a references or rename job that is
  queued and holds one makes the server's thread wait until that job starts, `$/cancelRequest` with it.
- A skipped `didClose` leaves the document open in the server, `frame_skip`.
- The sessions that are refused memory reach neither the probes of `initialize` nor a refusal outside a `catch`,
  `lsp.message` and `lsp.check`.
- `textDocument/prepareRename` answers nothing where a rename is refused, and drops the reason, which the client shows
  only once the new name is typed. It also asks for no other file, so it can offer a name whose rename is refused.
- A rename leaves out a file whose import names a pipe; `nya check` refuses such an import, N0002.
- A load is not cancelled by the next edit. Of two open files of a project that import each other the first opened is
  the root, so what shows can depend on the order. The dump shows no documents and programs of the server.
- A form of a later phase in a file of `std/`, met only by an instance or by another file's body, has no note; the
  remedy is one at the declaration passed over, `Database::names_diagnostics`. The same holds for a field's default.
- `r402_headless_every_example_and_std_file_parses_and_diagnostics_equal_check`, P4, waits for `std/` to check.
- The time from an edit of an import to its diagnostics on a million lines, R-312, is not measured since
  `Loaded::refresh` asks the disk for each held file.
- `nya watch` has to call `Database::precedence_hold` between a load and its check, as the server does.
- R-066's code action that moves a capture block into a function, P5.

Targets with 32-bit pointers:

- Code for `riscv32-none`, R-012, the first target with 32-bit pointers, designed in
  `.git/findings-2026-12-31/embedded-design.md`. The checker, the interpreter, the lowering and the table of targets
  have it, and `nya build` ends in `not supported yet: P8` before it lowers. Still open: the row's `built_from` in
  `crates/nya_native/src/target.rs`, atomic operations without instructions for them, R-202, the entry, the link and
  QEMU's `virt`; its interfaces from `nya bind`; and a `ptr` lane in a shader built for it, `size_of` in
  `crates/backend/src/codegen_spirv/words.rs`. `crates/fuzz/src/generate_ir.rs` makes modules with pointers of 8 bytes
  alone. For `x86-linux` the IR also takes the alignment of 8 bytes, which `IrFunction::size_align` gives as their size.
- The fuzz targets that call `value_graph_read` and `data_loads_back` of `crates/fuzz/src/targets.rs` make and read
  pointers of 8 bytes alone.

#### What the last reviews of the simulation and the memory system left

- `memory.no_scope_left_open` misfires once production code uses `scratch_with`: a job that waits for a nested run
  inside a scope runs other jobs on its stack, and the law counts the outer scope. Before the first stage moves to
  scratch.
- `current_replace` gives no guard when the job's memory is the thread's already, so a guard leaked in such a job is
  neither reported nor undone. A guard kept past a caught refusal can match the number of a later one.
- Two guards of context hooks that both panic in one job end the process, `crates/harness/src/jobs.rs`. No production
  code sets a hook, so the whole mechanism may go (HARNESS-17).
- `SimulatedBudget::take_refused` logs a refusal by the machine as `MemoryCeiling` whenever a ceiling is set, and
  `fault_add` logs under the lock of the faults, which would lock twice once trace rings take from a `Memory`.
- `nya bind`: of two runs on one header at once the second ends with "it changed during the run"; a `.ni` file that may
  be written but not read is refused; a new `.ni` file is written in place, so a failed write leaves a part of it until
  the next run.

#### What the audit of the library asks of the compiler

Left by the audit pass of 2026-12-25 over `lib/std` and `lib/engine`, whose summary, `~/projects/AUDIT_SUMMARY.md`
outside the repository, gives each with its options. The recommended option is taken, by "take the defaults", and enters
the specs with the change that builds it. Each is new to the language or its intrinsics, so each is a feature of its
own, which waits only for files that a step of the refactor has reserved.

- The interpreter does `memory.copy`, `move` and `fill`, `hash.word_read` and `Arena.grow` itself, as intrinsics of
  R-247: they reach the C library and `meta.address`, which R-077 and R-327 bar at compile time. Not taken: a
  `meta.in_interpreter()` and a table of C functions the interpreter evaluates.
- `meta.in_shader`, R-095, is declared nowhere, so its use is N0008. Until it stands, `memory.copy`, `move`, `fill` and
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
- `lib/std/text/bidi_table.nl` in `query` takes 3.3 s alone in the fuzz build, 2026-12-30, and passed 10 s under load.
  An input past 10 s alone fails `cargo xtask fuzz-smoke`.
- `examples/hello_cli/main.nl` in `language_server` takes 4.6 s in the fuzz build, under half its limit. It timed out
  the gate of 2026-12-26: a rename of a name without a meaning read the syntax of every declaration of each file that
  holds the name, the library's too. It reads that of the types alone now, in the files that hold an enum, and a program
  of eight lines went from 20.6 s to 4.3 s. What is left is mostly the target's own read of the library and the server's
  cold load, done twice. A bound that does not move with the load wants a step count of the harness's meter, not a
  clock.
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
  before P7's gate tests are written. `nya test` then compares what the example prints and shows the difference. The
  designer again: "compiling examples is already part of ci, but small inline examples in doc strings are an overlook".
  Today nothing reads the 304 blocks fenced `nya` in 269 files of `lib/`, so one that no longer parses or checks goes
  unseen until P7. First step, before P7: `cargo xtask ci` parses each block as the body of a function in its
  declaration's scope, and checks it once its file checks whole.
- Left by the landing of the parked branches, 2026-12-26, reviews in `.git/findings-2026-12-25/review-land-*.md`:
  - `cargo xtask parent --tier full` has not run on any of them, and a whole `cargo xtask same` over a real compiler
    change is owed.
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
  - A11 has its unit test but no golden run over a file with CRLF line ends, which the audit asked for.
  - `tests/frontend/project.rs:88` and `:104` name `lib/std/build.nl` as a made-up path in a simulated tree, where the
    file is now `lib/std/build/index.nl`; renaming it rehashes a gate test.
  - LANGUAGE_SPEC writes `develop corpus -lines n -seed s`, the `driver` bench line `develop lex -lines 100 -seed 1`.
  - `lib/std/test/run.nl` writes the flags `-child-first` and `-child-step` while its `Options` fields are
    `child_first` and `child_step`; whether a child process ever receives them is not checked.
- `stage.check_ahead` stands at 191.8M instructions, over its budget of 185.9M and under its limit of 204.5M; the next
  change that makes the check ahead cheaper lowers the row.
- The overload generator, `crates/fuzz/src/overloads.rs`, attaches shifts to unsigned integers, which `language/core`
  alone may do, R-222; the `overload` target therefore checks its cases over a prelude without the scalars' operators,
  and the oracle knows no core shift, no postfix operator and no vector. Before `r282_return_type_overload_differential`
  runs the same programs through `nya run` at P6, the generator draws a symbol of its own for them.
- `const (_ plus _) := fn(...)` and `const u8.(_ plus _) := ...`, names that lead with a hole and have words alone, read
  as patterns of names: the declaration is `not supported yet: P6` and a use of it is `N0003`, where R-192 wants the
  error of a form that no use reaches at the declaration. The hand parser and the tree-sitter grammar must learn it
  together, since `parse_compare` holds their trees equal.
- Two scopes that each declare a form of one shape and are imported together are `not supported yet: P2` at a use, and
  no error at the import, where R-270 wants the error at the import; its gate test is open.
- A member lookup in a template's quote, `$walked.walk()`, takes the attachments of the expansion site as R-271 says;
  an operator the quote writes is the free one of the template's own scope.
- A generic call that only a literal binds takes its default as an operand, R-261: with `id := fn(a: $T) -> T`,
  `id(5) + w` over a `u64` is an error, where R-282's hole would take the type of the operand beside it.
- A generic candidate over several arguments that wait has a fit for each choice of their types, and past 1,024 it is
  reported as not supported yet, P2: R-282 wants work that grows with the candidates, never with their combinations.
- `lib/std/http/auth/attestation.nl:110` divides an `s64` by an `s64`, which R-116 refuses;
  `accounts/internal/moment.nl` has the right form. The file stands in the list of files of `std/` that do not check
  yet, as `moment.nl` and `crypto/totp.nl` do, whose `Ordered` the prelude lacks until `wip/std-prelude-2`.

### Open work: library, engine and shaders, waiting

These wait by the designer's order of 2026-12-25, "ignore the library so far. We only focus on the compiler."

- Where `lib/` stands, each of its 550 files checked alone with `nya check` for `x86_64-linux` on 2027-01-02. An error
  is counted once, at its place:

  | part | files | clean | with errors of their own | errors |
  | :--- | ----: | ----: | -----------------------: | -----: |
  | `language/` | 1 | 1 | 0 | 0 |
  | `std/` | 310 | 5 | 242 | 2,363 |
  | `engine/` | 239 | 1 | 141 | 830 |

  Clean are `language/core.nl`, `std/io.nl`, `std/meta.nl`, `std/geometry/spatial/index.nl`, `std/text/bidi_table.nl`,
  `std/text/casing_table.nl` and `engine/ui/page_differences.nl`. Of the others 521 end in errors, most often of a file
  they import, and 22 stop at a later phase: 18 at P5, 2 at P6, 2 at P9.
  The main causes, by count, beside `context` without an import, 370, which is no error any more: `meta.Location` 270,
  `Writer` 222, `kernel32` on this host 158, SDL's archive not built in that clone 146, `Any` 128, `Declaration` 73,
  `orm.Id(M)`, a generic `distinct`, 67, `maximum` 63, `resource` 63, the shape `Float` 62. The most errors:
  `std/types.nl` 169, `std/math/index.nl` 139, `std/check.nl` 91, `std/crash.nl` 57, `std/http/route.nl` 50 and
  `std/os/windows/process.nl` 50.
- Eleven fields of the library default to `context.allocator`, `memory: *mut arena.Arena = context.allocator;`, which
  R-326 refuses, since a field's default is computed at compile time, N0017: `std/terminal.nl:917`,
  `std/console/shell.nl:110`, `std/control/index.nl:124` and `:852`, `std/platform/interprocess.nl:303` and six of
  `engine/ui/`. Each is to be an optional arena, or to be given where the options are read.
- The library puts a `.count` in a `u64`, or a `u64` in a count, in 63 places that `nya check -target riscv32-none`
  alone refuses, R-012, seen on 2027-01-02 by checking each file of `lib/` for `riscv32-none` and for `x86_64-linux`. A
  place takes `meta.Count`, or the `u64` it widens to, whichever it means. Most files stop at other errors first, so
  more show once those are gone: `engine/skeleton/index.nl:207`, `engine/skeleton/player.nl:408`,
  `engine/ui/desktop/code_editor.nl:315`, `engine/ui/painter.nl:456`, `engine/ui/shapes.nl:428`,
  `std/allocation.nl:93,102,665,1064`, `std/console/prompt.nl:49,59,76`, `std/console/shell.nl:327,331,355,367,368,431`,
  `std/control/index.nl:151`, `std/crash.nl:190,194`, `std/crypto/hash.nl:347`, `std/db/failure.nl:37,167`,
  `std/db/notice.nl:57`, `std/db/record.nl:53`, `std/http/idempotency.nl:232`, `std/http/wire.nl:157,170`,
  `std/live.nl:155,189,200,356,360,541`, `std/log.nl:365,478,1644`, `std/mcp/index.nl:218`,
  `std/os/linux/file.nl:472,515,598`, `std/os/linux/keyring.nl:233`, `std/os/linux/page.nl:73`,
  `std/os/linux/thread.nl:268`, `std/os/socket.nl:513`, `std/os/windows/file.nl:403,414,1048`,
  `std/os/windows/page.nl:127`, `std/os/windows/process.nl:770`, `std/os/windows/start.nl:148`,
  `std/os/windows/terminal.nl:380`, `std/permission/index.nl:167`, `std/process.nl:941`, `std/profile.nl:150`,
  `std/random/index.nl:555`, `std/serde/ns_schema.nl:466`, `std/terminal.nl:845`, `std/text/index.nl:418,670,1092`,
  `std/time/rate.nl:155`.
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
  compiler of 2027-01-02 meets with 629 errors, 489 with the archive of SDL. All need a `build.nl`, P5, one at the root
  too, which would stop `nya run examples/hello/main.nl` until it runs.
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

No file of `engine/` has been compiled or run. Checked alone on 2027-01-02, 141 of its 239 files have 830 errors of
their own, see the table above, most of them from what `std/` and the prelude lack; `wip/std-prelude-2` holds the
library's own prelude, which has to reach the trunk first. It waits as the library does. Nothing below holds a phase;
each is a point a review left, by file and place.

- `engine/ui/desktop/data_table.nl` binds `$State` four times over its own `State`, an error by R-210.
- `engine/skeleton/index.nl` gives `hash.of` a `.{ ... }` whose values have no names, which no `$T` takes, R-102;
  the tuple `( ... )` is meant.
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
`accounts/model.nl`, `accounts/passkey.nl`, `accounts/password.nl`, `accounts/risk.nl`, `accounts/second_factor.nl`,
`accounts/throttle.nl`, `allocation.nl`, `arena.nl`, `bench.nl`, `bits.nl`, `build/index.nl`, `check.nl`, `cli.nl`,
`color.nl`, `console/builtin.nl`, `console/call.nl`, `console/command.nl`, `console/complete.nl`, `console/follow.nl`,
`console/line.nl`, `console/shell.nl`, `console/variable.nl`, `container.nl`, `context.nl`,
`control/index.nl`, `convert.nl`, `cpu.nl`, `crash.nl`, `crypto/aead.nl`, `crypto/big_numbers.nl`, `crypto/counter.nl`,
`crypto/ecdsa.nl`, `crypto/exchange.nl`, `crypto/hash.nl`, `crypto/minisign.nl`,
`crypto/secret.nl`, `crypto/totp.nl`, `db/backup.nl`, `db/blob.nl`, `db/connection.nl`, `db/database.nl`,
`db/failure.nl`, `db/migrate.nl`, `db/record.nl`, `db/storage.nl`, `db/writer.nl`, `encoding.nl`, `environment.nl`,
`error.nl`, `file.nl`, `flags.nl`, `geometry/height.nl`, `geometry/spatial/search.nl`, `geometry/tile.nl`, `gpu.nl`,
`handle.nl`, `hash.nl`, `heap.nl`, `hot.nl`, `html.nl`, `http/auth/answers.nl`, `http/auth/attestation.nl`,
`http/auth/files.nl`, `http/auth/mail.nl`, `http/auth/routes.nl`,
`http/auth/session_sockets.nl`, `http/auth/signed_in.nl`, `http/client.nl`, `http/cross_origin.nl`, `http/exchange.nl`,
`http/guard.nl`, `http/headers.nl`, `http/idempotency.nl`, `http/message.nl`, `http/multipart.nl`, `http/network.nl`,
`http/openapi.nl`, `http/permissions.nl`, `http/plain.nl`, `http/request.nl`, `http/response.nl`, `http/route.nl`,
`http/router.nl`, `http/schema.nl`, `http/server.nl`, `http/sockets.nl`, `http/static.nl`,
`http/transport.nl`, `http/webhook.nl`, `http/websocket.nl`, `http/wire.nl`, `iter.nl`,
`job/current.nl`, `job/index.nl`, `keyed.nl`, `list.nl`, `live.nl`, `log.nl`, `map.nl`, `math/elementary.nl`,
`math/index.nl`, `math/noise.nl`, `math/numerics.nl`, `math/shader.nl`, `math/transform.nl`, `mcp/index.nl`,
`memory.nl`, `net/conditions.nl`, `net/identity.nl`, `net/index.nl`, `net/loopback.nl`, `net/session.nl`,
`net/transport.nl`, `orm/checker.nl`, `orm/index.nl`, `orm/migration.nl`, `orm/model.nl`, `orm/parser.nl`,
`os/linux/crash.nl`, `os/linux/file.nl`, `os/linux/gpu.nl`, `os/linux/host.nl`, `os/linux/keyring.nl`,
`os/linux/local_socket.nl`, `os/linux/page.nl`, `os/linux/process.nl`, `os/linux/signal.nl`, `os/linux/start.nl`,
`os/linux/terminal.nl`, `os/linux/thread.nl`, `os/linux/time.nl`, `os/page.nl`, `os/raw.nl`, `os/socket.nl`,
`os/socket_linux.nl`, `os/socket_ring.nl`, `os/socket_windows.nl`, `os/windows/code.nl`, `os/windows/crash.nl`,
`os/windows/file.nl`, `os/windows/host.nl`, `os/windows/keyring.nl`, `os/windows/page.nl`, `os/windows/pipe.nl`,
`os/windows/process.nl`, `os/windows/random.nl`, `os/windows/security.nl`, `os/windows/signal.nl`,
`os/windows/start.nl`, `os/windows/terminal.nl`, `os/windows/thread.nl`, `os/windows/time.nl`, `permission/index.nl`,
`permission/store.nl`, `platform/index.nl`, `platform/interprocess.nl`, `platform/signal.nl`, `process.nl`,
`profile.nl`, `qr.nl`, `random/index.nl`, `rect.nl`, `serde/exact.nl`, `serde/input.nl`, `serde/inspect.nl`,
`serde/json.nl`, `serde/json_schema.nl`, `serde/mend.nl`, `serde/nc_evaluator.nl`, `serde/nc_value.nl`,
`serde/ns_binary.nl`, `serde/ns_schema.nl`, `serde/ns_text.nl`, `serde/plain.nl`, `serde/type.nl`,
`set.nl`, `sim/digest.nl`, `sim/disk.nl`, `sim/fault.nl`, `sim/host.nl`, `sim/model.nl`,
`sim/platform.nl`, `sim/record.nl`, `sim/schedule.nl`, `sim/timeline.nl`, `sim/world.nl`, `slice.nl`,
`sql/index.nl`, `sql/syntax.nl`, `start.nl`, `terminal.nl`, `test/index.nl`, `test/invariant.nl`, `test/property.nl`,
`test/report.nl`, `test/run.nl`, `test/source.nl`, `test/tags.nl`, `text/bidi.nl`, `text/casing.nl`, `text/hole.nl`,
`text/index.nl`, `text/lexer.nl`, `text/number.nl`, `text/value.nl`, `thread.nl`, `time/index.nl`, `time/rate.nl`,
`time/zone.nl`, `trace.nl`, `types.nl`, `url.nl`, `uuid.nl`, `validate.nl`, `version.nl`, `workflow/inspect.nl`,
`workflow/kind.nl`, `workflow/model.nl`, `workflow/queue.nl`, `workflow/run.nl`, `workflow/schedule.nl`,
`workflow/worker.nl`.

The test reads `std/` as one program without the C bindings, and two kinds of mistake do not count in it. A binding that
is missing is no mistake of the file that imports it: `nya check` over `crypto/ecdsa`, `crypto/library`, `crypto/rsa`,
`crypto/password`, `crypto/signature`, `db/retention` or `db/database` alone ends in N0007 for `tomcrypt`, `monocypher`
or `sqlite`. A body the test meets a later phase's form in gives none of its mistakes, where another program that
imports `std/` may: in `orm/schema`, `or` on an `Option` of a pointer and the index of a `String`.

Two mistakes known of these files:

- 60 files of `std/` and 41 of `engine/` write `#resource.Release` before a type, and nothing in `lib/` declares a scope
  or a value `resource`. Where a form of a later phase stops the check of the type first, the N0008 stays hidden, so
  files that are not named above, those of a password and of a signature among them, get one once that form is built.
- `assert` with one argument, as `assert target.count == source.count;` in `memory.nl:22`, stands at 22 places of `lib/`
  and is N0003: no form `(assert _)` is declared.

One of them is right and waits for what the compiler or `std` lacks: `u32.maximum` in `geometry/spatial/search.nl`.

One more, seen while reading, which no check reaches yet:

- `bits.nl`, in the function that returns `member < set.capacity and set.view()[member]`, gives a `b1` where `and` takes
  a `b8`.

Four files break a rule and are to be changed: `math/elementary.nl:285`, R-210, `crypto/minisign.nl:215`, R-106, and
`sim/host.nl:57` and `job/current.nl:14`, R-238.

In the places below the checker answers falsely: the file is right, and the checker reports a mistake where it should
build the form or refuse it as "not supported yet". Each false answer is older than the clauses of `requires`. One place
of each form:

- `accounts/model.nl:32`, the parameter of a distinct type, `distinct(M: type)`: "takes 0 arguments, given 1".
- `crypto/signature.nl:65`, an `@implicit` conversion function, `Slice(*u8)` into `Sensitive`, R-279: "expected
  `Sensitive`", once the N0007 of its binding, which comes first today, is gone.

Open, whether the file, `std` or the compiler is to change:

- `sim/disk.nl:404`: `!` on a result whose error is `s32`, where `Result.(_!)` requires a union. The check gives no
  error there today, only at lines 1005 and 1431.
- `os/windows/random.nl:11`: the C library `bcrypt`, which is neither the platform's `c` nor one built here.

## Questions

For the designer. Each has a recommendation, and work that does not depend on one goes on.

1. P13's exits and P8's need an aarch64 device, a Windows host and a soak of 24 hours. Which of them exist?
2. Smaller points of the language, `L-3` to `L-11` in `.git/findings-2026-12-26/language-1.md`, which had no
   recommendation before. Recommended: a warning where `let kept := v` in `for v in &mut xs` keeps a pointer that is
   written through while `kept` lives; shadowing by scope alone, whether `mut` or not; `case 1 ..` legal, as `xs[1 ..]`
   is; a write through a `mut` capture checks the variable's clause as any write does; the own scope's attachment wins
   over a new one of the prelude, with a warning; a table of the three brackets after a type in the spec; and as they
   are, the options of a scope and of a type, `@c_import` on each function, `b1` beside `b8`.
3. `#define N 5ll` binds untyped, `pub const N := 5;`, R-304, as every macro of number literals does, so that
   `SDL_Init(SDL_INIT_VIDEO)` checks for `u32` and `c_uint` alike. Where nothing gives `N` a type it is an `s32`, R-261:
   `printf("%lld", N)` compiles, and the variadic C function reads eight bytes where four were passed. R-304 asks the
   caller for `c_longlong.(N)`, and no error says so where it is missing. May a macro whose literals have the suffix `l`
   or `ll` keep C's type instead, `pub const N: c_longlong = 5;`? Recommended: yes. The suffix says that the width
   matters, and `u` alone, as in `0x20u`, stays untyped. The price is a conversion where such a macro goes to an
   `int64_t`. The other way is an error at an untyped constant of a binding that is an argument of `...`.
4. May a single file built for `none` give a static library, `out/bin/lib<name>.a` with its `@c_export` functions,
   without a `build.nl`? R-008 says that a single file builds for every target but `none`, since only `build.nl` states
   the memory layout of an executable, R-181, which a library does not need. Recommended: yes. Otherwise the first
   program on an ESP32-C3 waits for `build.nl`, P5.
5. From the review of the code of 2026-12-31, findings 13 and 14. May rustfmt break chains past 80 columns and struct
   literals past 60, `chain_width` and `struct_lit_width`, where PROJECT_SPEC states one width of 120? It costs lines of
   the budgets and one commit over every file. Recommended: yes, once no branch is open and a try on `expand.rs` shows
   what it costs. And may listed tests be rewritten to a common helper, each rehashed? Recommended: no, new tests alone
   use it.
6. From the reviews of 2027-01-02, as are 7 to 15. Where a report left a choice open, the recommendation is the agent's:
   `PRECEDENCE`, the comments on fields, 11, and the last two of 15. The language. Is a constant attached under the name
   of a union's variant refused, as for an enum's value and a struct's field (LANGUAGE-9)? Recommended: yes. Are
   `size_hint` of a walk and the four limits of LANGUAGE-15 part of the language? Recommended: yes, each in the
   requirement it belongs to. Does `PRECEDENCE` stay `pub` in the prelude? Recommended: yes, and R-258 names it.
7. From the same reviews, the style of a file (RUST-14): `l-style` says bottom-up, AGENTS.md says the order of the
   steps, and of 124 files 35 keep the one, 24 run top-down and 65 neither. Recommended: constants and types, then the
   steps in order, then the helpers. And is a comment on a field banned, as PROJECT_SPEC has it, or allowed where it
   gives a reason, as `l-style` has it? Recommended: allowed.
8. What a program sees of a form that waits for a later phase (DRIVER-1): LANGUAGE_SPEC has a text on standard error,
   COMPILER_SPEC, Failure modes, a diagnostic at its place. Recommended: the diagnostic, with exit code 2 where nothing
   else is wrong. Then every site of a later phase is edited, 177 of them (DRIVER-1), where CHECKER-6 keeps them and
   turns only a signature's wait into data. Recommended, by the agent: DRIVER-1, which also ends the errors that such a
   form hides.
9. What the gate runs, from the review of the tools. May `parent` judge added tests alone, since the marks of passes now
   hold the others (TOOLING-3)? It takes 22% of a gate, and it changes a rule of honesty. Recommended: yes, after the
   next `cargo xtask ci full` has written its marks. May the 874 open tests of later phases run in `ci full` alone?
   Recommended: yes. Does `crates/fuzz` count as tooling under the ceiling of 1.5 times? With it the ratio is 1.75, and
   without it 1.44. Recommended: build the check with today's reading first.
10. Is `tests/golden/language.md` formatted in one commit, but for the cases about formatting (AROUND-2)? Its cases are
    hashed gate tests in part. Recommended: yes, with no branch open.
11. The library's words, before R-239 fixes some of them: `contains` or `has`, 23 and 9 uses; `remove`, `free` or
    `delete`; `Error` alone or also `Problem`, `Refusal`, `Failure`, `Fault` and `Refused`; the place of the parameter
    `memory`, last in 450 of 822 (AROUND-34 to 38). Recommended: `contains`, `remove`, `Error`, and last.
12. The checker. Do CHECKER-1 to 4 go before any further fix of a single operator or of `noreturn`? Recommended: yes.
    CHECKER-5 may change which programs are taken where its two judgements differ. Recommended: the argument's one, each
    difference reported first.
13. The back end. Does lld run inside the process for ELF before P8? The linker takes 194 ms of a debug build of a
    million lines. Recommended: yes, once lld is measured on the same objects. Does inkwell go, which R-069 names and
    one file uses? Recommended: yes, after the refactor's step to direct calls.
14. The language, LANGUAGE-API-1 to 5, each with programs before and after in the report. One template for each form,
    with or without label and `limit`, which ends 13 of 31 in the prelude. No composite index names, `(_[_][_])`, whose
    only use is the prelude's for `u8[3][4]`, and with them three open gate tests of P2. No `limit calls`, which nobody
    wrote. The compiler never runs the default build program, for which it has a table. No `@override_syntax` and no
    `@single`, both unused. Recommended: yes to each, less strongly for `@single`, which works. The category vocabulary
    of `std`, of which three names are used, stays for now and is asked again at P6.
15. The specs. Is the gate of 1 s for a million lines yours alone to raise (SPECS-1)? Recommended: yes, and R-014 says
    so. Does `cargo xtask ci full` keep its limit of 15 minutes, where a run takes over 35 (SPECS-12)? Recommended: it
    stays as a stated miss until the night run exists. Does the limit of eight parameters hold for nya code too, where
    R-138 says "as many parameters as it needs" (SPECS-23)? Recommended: no, for the compiler's Rust alone.

## Last stop

2027-01-02. `refactor/gate-hashes`, the first of the ten branches of that day, is on `master` with its `cargo xtask ci
fast`; nine are open. `cargo xtask ci full` over 39b222485 took 6,673 s beside ten agents and failed in six fuzz runs
and in no test: four in `expand`, see Bugs, and two at the limit of 10 s under load, `query`, which takes 7.3 s alone,
and `language_server`. Clauses of wall time, mutants and `nya-sim` were skipped. The last one that passed is that of
`1e31186cc`, 2026-12-30. The benchmarks follow the last branch.
