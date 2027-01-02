# nya: the compiler

How the `nya` compiler is built, in Rust over LLVM: the shape the language of `LANGUAGE_SPEC.md` is implemented in,
and the requirements on that shape, each in the section it governs.

nya's design is three files, one requirement id space across them: `LANGUAGE_SPEC.md`, how the language and its
`nya` command work; `COMPILER_SPEC.md`, how the compiler is built, with every requirement on its construction, its
queries, caches, backends, oracles and the sockets it serves; `PROJECT_SPEC.md`, how the project is worked on, its
conventions, layout, plan and the dated log of every decision. A section named in one file may live in another; its
name is unique across the three. The conventions every change follows are How to use these documents, in
`PROJECT_SPEC.md`.

# Compiler architecture

The compiler is written in Rust over LLVM, and it is built the way a nya program is. It is fast, simulated with seeds
and faults, traced, benchmarked against budgets and fuzzed from its first query on. Its data is laid out as arrays, not
graphs; its memory is reserved up front and never asked for per item, R-378; and its work runs in batches over every
core, R-015. One million lines per second for a whole debug build is the minimum, R-014.

## Which parts stand

This document describes the whole compiler, in the present tense, the parts not written yet among them. The table says
which stand on 2026-12-26. A part that is not in it stands for the forms of the phases worked on so far, and a row
leaves the table in the change that lands its part. The refactor of R-378 was approved on 2026-12-25; `docs/TODO.md`
holds its steps and which are done, and what the text below says of it is the design, never the state. PROJECT_SPEC,
Phases, says what each phase closes, and a form of a later phase is a reported error, Failure modes.

| part | stands today | what is missing, and its phase |
| :--- | :----------- | :----------------------------- |
| simulation driver | `cli::run` over the simulated platform, in the tests | the `nya-sim` binary and the `simulation` feature, P0, before its gate run; until then `cargo xtask ci full` skips that step, and a failure replays through `NYA_SEED` or `-compiler_seed` |
| injected faults | those of files, the clock, standard output and the linker's spawn, memory the machine refuses, and a panic at a named probe | each other row of the fault table, with its mechanism: a failed spawn P4 for the executor and P8 for a runner; a cancelled request P2; an evaluation past its memory P3;  an edit racing a build, the agent loss and the corrupt cache file P4; the git remote's and the macro host death P5 |
| schedule exploration | seeded schedules of the `SimulatedExecutor` | the `sync` facade and its runs under `shuttle`, P4 |
| live invariants | the tables of Live invariants and the properties the seeded suites check | the reorder buffer's invariant, P5 |
| parallel stages | parsing and code generation run in jobs, one job per file or module, each with a database clone of its own; the declarations, instances, constants, reports and the lowering of a check run in ranges through `batch_run`, Checking on all threads | the rounds of the names used of outlined files, which one thread finds, and code generation in ranges: the refactor of R-378, P0 |
| loading of `std/` | every import of a file of `std/` is followed, and each file behind it read into its outline, of which nothing is checked or reported | an import that is followed only once a declaration the program reaches names it, R-258, `docs/TODO.md`, Open work |
| memory | `mimalloc`; a vector for each list, answers as vectors behind an `Arc`, scratch as vectors kept per thread, `FxHashMap` and `BTreeMap`, a `Box<str>` per name; a debug build of 84 100 lines makes about 4.6 million allocator calls | the stages' use of the four holders of The memory system, which stand, the kept forms of What the queries keep, and the interned lists `TypeList` and `OffsetsId`, for which an instance's key holds a vector: the refactor of R-378, P0 |
| one lowering in a build | a build lowers each function twice, once to hash it and once for its module | One lowering in a build: the refactor of R-378, P0 |
| the scheduler | none, an edit asks through the program's files | the project's scheduler with its reverse index and `schedule.asked`, and `salsa.bookkeeping_ns`, P4 |
| loops over flat arrays | scalar, the outline in blocks of 64 bytes | `crates/frontend/src/blocks.rs`: the refactor of R-378, P0 |
| gates of memory and threads | the counting allocator, the scaling gate but for LLVM's own calls, stored types, salsa's macros in one file, and `cargo xtask same` | overlap by a meeting point, growth, reservation, cache, the ceilings and the check of `cycle_result` over spans: the refactor of R-378, P0 |
| TPDE | none, `debug` through LLVM `-O0` everywhere | `debug` on Linux through TPDE, R-294, once it passes its trial, which it failed on 2026-12-31 |
| `nya doc` | the command's row | `crates/documentation`, P2 |
| caches on disk | none, objects written under `out/cache/` for the link alone | the machine code cache of R-017, mapped by `memmap2`, P4 |
| ORC and hot reload | none, `nya run` building ahead of time | ORC under `nya run`, tier-up, the watcher, the agent `std/hot` and `nya watch`, P4 |
| macros, reflection, the message loop | templates, and constants through the interpreter | macros that run code and their host process, `meta` handles, `build.nl`, `BuildOptions`, `call_graph`, `tagged`, git imports, P5 |
| linking and targets | the system `cc` links for the host | lld inside `nya`, the other targets' links and runners, P8 |
| `release` | LLVM `-O2` with one module per file | codegen units and ThinLTO, P10 |
| shaders | the SPIR-V backend over nya IR, and `gpu.spirv` for the vertex and fragment entries the checker takes | compute entries, `gpu.wgsl`, `gpu.shader_info`, `gpu.pipeline`, `-compiler_dump spirv`, P10 |
| debugging | none beyond the trap's own line | debug info, the stack trace, crash reports, the debug adapter, record and replay, P10 |
| crates and commands of Dependencies | those in `Cargo.toml` | `notify`, `notify-debouncer-full` and `memmap2`, P4; `gix`, `rustls` and `rustls-platform-verifier`, P5; `object` and `aws-lc-rs`, P8; `bytemuck`, `arbitrary` and `cargo xtask coverage`, with their first use |

## Decisions at a glance

| decision                | choice                                                                                | status          |
| :---------------------- | :------------------------------------------------------------------------------------ | :-------------- |
| incremental engine      | salsa, R-003, one database for build and language server                              | decided         |
| query grain             | per declaration and per function instance, `body_check` then `function_code`, behind a project-owned scheduler | decided |
| syntax tree             | flat struct-of-arrays per file, lossless, Zig's layout, not rowan                     | decided         |
| checked program         | per-instance `CheckedBody` of parallel arrays, types as interned `TypeId`             | decided         |
| internal IR             | one typed SSA CFG per function instance, nya IR, for LLVM; SPIR-V from regions, R-090 | decided         |
| compile time execution  | a register bytecode compiled from the checked bodies, frames and registers in a heap arena; hot functions tier up to ORC `-O0`, R-345 | decided |
| backend                 | LLVM the one lowering for the CPU, R-069; on Linux `debug` compiles that LLVM IR with TPDE once its trial passes, R-294; SPIR-V the shader backend, R-090 | decided |
| debug and hot reload    | LLVM `-O0`/`-O1` per file, ahead of time and through ORC, TPDE for `debug` ahead of time on Linux once its trial passes, R-294, agent `std/hot`, R-069, R-019 | decided         |
| release                 | LLVM `-O2`, parallel codegen units and ThinLTO, R-069, in `bench` and `profile` too   | decided         |
| linking                 | lld linked into `nya`, R-011                                                          | decided         |
| build metaprogram       | a message loop in `build.nl`, R-260, delivered in canonical order and journaled       | decided         |
| `?*T`                   | one pointer, address zero is `.none`, R-254                                           | decided         |
| every other `?T`        | an explicit tag unless `T` declares `@niche(value)`, R-330, then that value is `.none`; `.none` is never a zero bit pattern | decided |
| language items          | `@lang(.name)` in `language` and `std`, one table, native mirrors held equal by a differential, R-401 | decided |
| tracing                 | the compiler's own per-thread ring of fixed events, not the `tracing` crate           | decided         |
| threads                 | one `Executor` trait, a work-stealing pool and a seeded simulated one; work in ranges of indexes, never a job per item, R-378 | decided |
| crates                  | `harness`, `frontend`, `backend`, `lsp`, `documentation`, `cli`, `nya` (the binary alone), `fuzz`, and `nya_native` for `unsafe` | decided |
| precedence              | a graph of named groups in `language/core`, chains parsed flat, a syntax-only fold, R-269 | decided         |
| syntax extension        | templates copied per operand shape; macros native, a vendored package's interpreted unless granted; code keyed by the IR hash of all it reaches, expansions by that key and the input hash, R-345 | decided |
| hygiene                 | scope-set semantics held as interned mark chains, syntax parameters, R-271            | decided         |
| overload resolution     | two passes, result-type sets bottom-up and the choice top-down, R-282                 | decided         |
| oracles                 | the generator's typed model and C twin, the brute-force resolver, the reference interpreter, R-346, R-349 | decided |
| IR semantics            | one opcode table, an IR verifier in the compiler's debug and fuzz builds, R-347       | decided         |
| interning               | our own sharded interners, lock-free reads for names and lock-free interning for the `TypeId` pool, salsa's for keys | decided |
| on-disk cache           | raw arrays in `out/cache/`, mapped and cast in place, xxh3-checked; no serde          | decided         |
| memory                  | one block of address space reserved at the first take, scratch in scopes, answers in one immutable block each, no allocation per item, The memory system, R-378; an arena of its own for LLVM; `mimalloc` in the `nya` binary for what is left, salsa's own among it, system malloc in tests | decided |
| lookups                 | an open-addressing table over scratch rows without an iterator; sorted rows wherever an order is visible; no `FxHashMap` and no `BTreeMap` | decided |
| diagnostics rendering   | the compiler's own renderer over a per-file line index, R-140                         | decided         |

## The model

Each idea has one shape. A new feature either fits one of these rows or is not added. The compiler mirrors the table:
each row has one representation in the checked program and one lowering.

| idea                  | the one shape                                                                                          |
| :-------------------- | :----------------------------------------------------------------------------------------------------- |
| a file                | `scope name;` on its first line, the file the scope's body, as a Rust `mod`, R-238                     |
| a name                | `const` at compile time, `let` and `let mut` in a body; `:=` infers, `: T =` states                    |
| data                  | `struct`, `union`, tuples, `enum`, `flags(E)`, `b1`, `distinct`, pointers, scalars; `std` types `T[N]`, `Slice(*T)`, `T[]`, R-277 |
| a value of data       | `.{ ... }` through the expected type's `(.{ _ })`, R-280, `T.{ ... }` where none is expected, a bare `.{ ... }` only to a `$T` parameter, R-102, `(a, b)`, `.variant(x)`, typed where it stands |
| behaviour             | `fn`; `Type.name` attaches one to a type, `value.name()` calls it, one value or a batch                |
| one name, many types  | overloads by parameter or return types, exactly one fitting each use, an annotation picking, R-186     |
| a default             | a trailing parameter's `= expression`, evaluated at the call site on every call, R-063                 |
| writing               | `mut`, on a local, a pointer or a string; a slice writes as `Slice(*mut T)`                            |
| a choice              | a pattern in the core `switch`, with guards and let-chains, R-276; `language/core`'s `if let`, `while let`, `let ... else` and `is` over it |
| absence and failure   | `Option(T)` and `Result(T, E)`, `?T` their shorthand, read by pattern, `!` and `?` to propagate        |
| null and zero         | `.none` is never the zero value, except a pointer's: `?*T` is one pointer, zero its `.none`, R-254     |
| compile time          | `const` and `$` parameters, both running ordinary code                                                 |
| generic types         | `struct(...)`, `union(...)`, `distinct(...)` with parameters; `requires` names the shapes they meet    |
| annotation            | `@` and a mark from the compiler's list, R-073; `#` and a struct value for data a library reads        |
| operators             | functions named by the expression they build, `Price.(_ + _)` attached or `(_ * _)` free, R-192        |
| operator binding      | declared precedence groups, R-269, fixity from spacing, R-257                                          |
| control flow          | `switch`, `loop` and `block` in the core; `if`, `while`, `for`, `unroll for`, `and`, `or` templates, R-275 |
| a library's syntax    | a compile time literal, `name"text"`, read by a function or a macro finding its own holes, R-195   |
| a type change         | `T.(x)` calls the operator `T.(_)`, declared in the scope of `T` or of the source type, R-044; `std/convert` for checked and lossy changes |
| implicit conversion   | one `@implicit` per site: the prelude's `widen` over `std/types`, or a scope's own where imported, R-279 |
| indirect calls        | `$` parameters at compile time, closures within a call, `std/registry` by name, `c_fn` to C, R-201     |
| a function with state | an explicit capture list, R-053; a run time closure lives no longer than the call it is passed to      |
| deferred evaluation   | a lazy `meta.Code` operand, R-268, a macro or a `meta.Expression` parameter, R-251, R-255           |
| ambient state         | `context`, R-200                                                                                       |
| effects               | `context` tables, called by the modules the build grants, never in a pure module or at compile time    |
| cleanup               | `defer` over `Type.create` and the function tagged `#resource.Release`, the leak checker keyed on the tag, R-188 |
| checks                | `requires`, `assert`, `#invariant`, simulation, fuzzing, `@check` over the typed program, R-246        |
| watching the build    | the message loop of `build.nl`, R-260                                                                  |
| a requirement         | a struct used as a shape, `requires T: A + B`, met only by the type's or the shape's own attachments   |
| a bound               | `limit depth N`, `limit calls N`, `limit iterations N`, standing where `requires` does                 |
| new notation          | an operator symbol or pattern with words, `{_}` blocks and pattern operands, R-270; a macro; a literal |
| concurrency           | threads running jobs over batches, requests and completions as data                                    |
| text for a machine    | a distinct type only its module builds, escaped or bound, never a `String`                             |
| registration          | a `#` tag on the declaration, named or `const _`, collected by `meta.tagged`                           |

## Pipeline and data structures

```
nya <command>
  -> loader: read the root file, follow `scope "..."` imports to a closed set of files    R-026 R-021 R-024
       fetch: each missing git import's commit through `GitRemote`, never in `nya lsp`  R-286 R-291
       checkout: write its tree under vendor/, no hooks, no escaping paths              R-292
  -> database (salsa), names resolved on demand in any order                             R-003 R-198
       SourceInput, SourceDirectory, EmbeddedFile (inputs) -> file_syntax: one parse, chains flat, + diagnostics
       file_precedence -> precedence_table -> expression_fold per declaration, syntax only  R-269 R-270
       file_summary -> declaration_syntax -> signature_syntax -> declaration_signature -> constant_value
       file_summary -> scope_declarations, names resolved per scope
       file_outline -> outline_named, in std/ and bindings/: a declaration parsed when the program first names it
       body_check per instance, compile time interpreter called from checking            R-077 to R-081
       templates copied once per operand shape, macro code native, cached               R-268 R-345
  -> @check functions and the build's message loop over the typed program                R-246 R-260
  -> CPU backend, LLVM IR: nya IR hashed per function instance, machine code per file      R-002 R-014 R-069
       a module per file at -O0 or -O1 in debug and dev, through ORC on first call under `nya run`; ThinLTO units else
  -> GPU backend: shader entries -> SPIR-V, at compile time on request                   R-090 to R-094
  -> linker: machine code, data, relocations, C archives -> one executable               R-011 R-012 R-013
```

Each stage is a salsa query or a pure function inside one. Every result keyed below the file is position-free, R-381,
so an inserted line leaves every result below it equal and salsa backdates it.

| stage            | query                                | output data                                                  | parallel grain   |
| :--------------- | :----------------------------------- | :----------------------------------------------------------- | :--------------- |
| load             | inputs `SourceInput`, `SourceDirectory`, `EmbeddedFile` | bytes through `FileSystem`, git clones through `GitRemote`   | per file         |
| lex and parse    | `file_syntax(file)`                  | one parse in scratch, and of it the summary, the diagnostics and a position-free copy of each declaration | per file |
| whole tree       | `file_parse(file)`                   | `SyntaxTree`: token and node arrays and `extra`, for the formatter, the dumps and the language server alone | per file |
| summary          | `file_summary(file)`                 | a part of `file_syntax`: scope line, declaration names and kinds (type, function, constant, import), signature syntax hashes, tags | per file         |
| outline          | `file_outline(file)`, `is_outlined(file)` | of a file of `std/`, `language/` or a shipped library's binding the command does not name: each top level declaration's name, kind and bytes, without a token or a tree | per file |
| outlined names   | `outline_keys(file)`, `outline_named(file, key)`, `outlined_attached(program, key)` | the keys of an outlined file's names, which answer for a name it lacks, the `DeclarationTable` of one name, and what the outlined files attach under one name | per file, and per name the program looks up |
| declaration syntax | `declaration_syntax(declaration)`  | the declaration's tokens and nodes, its part of `file_syntax`, position-free, R-381, compared by value | per declaration |
| signature syntax | `signature_syntax(declaration)`      | the copy with its body removed, the one input of `declaration_signature`, R-381 | per declaration |
| scopes and names | `scope_declarations(file)`           | `DeclarationTable` sorted by name, overload sets as ranges   | per file         |
| body constants   | `body_summary(declaration)`, `body_declarations(declaration)` | the constants a function's body declares and the tags the declaration holds, each a constant without a name, R-073, with their positions in its copy and the locals their types, signatures and values name, R-210, and their `DeclarationTable` with each one's block and locals, position-free | per declaration that holds one |
| aliases          | `alias_target(declaration)`          | what `const area := geometry.area;` or a scope pattern's name finds, followed to its end on a stack of its own, nothing for one on a cycle or past 256 needs, and `alias_as_written(declaration)`, the same with each import that sets parameters leading into the file as written, for what a declaration needs | per alias |
| needs            | `declaration_needs(declaration)`, `needs_too_long(declaration)`, `needs_past(needs)` | the declarations a constant's type and value, a type's layout and counts or a function's signature need, a member of a constant needing the types that one holds, whether they run past 256, and every declaration of which that holds, found by one pass once a run is past 16 needs or 256 declarations, R-198 | per declaration, the last per program |
| values of enums  | `enum_value_names(declaration)`      | the names of an enum's values, sorted, from its syntax alone, for a search that its signature waits for | per enum |
| names of parameters | `compile_time_names(function)`     | the names of a function's compile time parameters, sorted, from its syntax alone, for each name looked up in its body | per function |
| parameters held  | `generics_held(program)`             | which parameters of each generic type a value holds by value, from syntax alone, asked only once one leads to more than 16 types | whole |
| cycles           | `cycles(program)`                    | every cycle of constants, aliases and types by the declaration it starts at, one search, asked only once one cannot be computed | whole |
| scope paths      | `scope_paths(program)`               | the first file of each scope path, R-025, for the error of a second | whole, cheap |
| import paths     | `import_scope(program, path)`        | the file or directory an import's path names, R-021, cycles allowed, R-024; no query holds the graph | per path, cheap  |
| directories      | `directory_scopes(directory)`        | the scopes a directory holds by name, R-021, sorted          | per directory    |
| names bound twice | `scope_diagnostics(file)`           | R-210's errors between a file's names, by declaration, position-free | per file |
| mistakes of `std`'s names | `name_diagnostics(file, name)`, `outlined_diagnostics(declaration)`, `outlined_duplicate(declaration)` | of an outlined file, the errors of `scope_diagnostics` for one name, what a constant or type has wrong beside its signature, and a second declaration of it, position-free, asked only for a name that an earlier search found clean | per name, then per declaration |
| file precedence  | `file_precedence(file)`              | the file's group literals and operators' `@precedence`, syntax only | per file  |
| precedence       | `precedence_table(program)`          | the graph of groups and each symbol's group                  | whole, cheap     |
| precedence of a copy | `precedence_part(program, operators)` | the part of that table that a copy's operators name, nothing where one is undeclared | per set of operators |
| language items   | `language_items(program)`, `language_item(program, name)`, `is_language_item(declaration)` | the `@lang` marks of `language` and `std`, R-401, and one item and one declaration of them, which is all that a check asks | whole, then per name and per declaration |
| fields of the context | `context_field_type(declaration, index)` | the type of one field that `std.Context` declares, which a body that names the field asks; the structs that `#context.Field` and `#context.State` make its fields, R-175, are no query but rows that the program's input holds, found by the files' jobs of a load and by an edit for the files it writes | per field |
| fold             | `expression_fold(declaration)`       | folded chains, matched shapes, adjacency errors              | per declaration  |
| signatures       | `declaration_signature(declaration)` | parameter and return `TypeId`s, defaults, `requires`, `limit`| per declaration  |
| shapes           | `shape_requirement(declaration)`     | the first attached declaration without a value that makes a struct a shape, R-223, so a literal of it is an error | per declared type |
| constants of shapes | `shape_constant_types(shape)` | the types that a shape and those it includes state for its constants, by name, R-223, in which each read of `T.bits` under a clause looks | per shape read so |
| constants        | `constant_value(instance)`           | its `Evaluation`: bytes, relocations, compile time handles, or why it has none | dependency order |
| failed constants | `constants_failed(program)`          | the constants without a value and the cycles among them, R-070, R-198, once each constant was asked for after those it reads | whole |
| a file's failed constants | `file_constants_failed(file)` | the same among the constants that stand in the file and those they reach, so an edit asks nothing of the rest of the program, R-016; a file with a generic function or a literal that captures reads `constants_failed` | per file |
| constant data    | `constant_data(instance)`            | a constant's blocks of read-only bytes and their relocations, which a function that reads it lowers to, R-070 | per constant |
| an index's input | `is_index_trapping(instance)`, `index_input(instance)` | whether a function is an index operator of `language` or `std` that reaches a trap, and its body as the callers lower it in the place of the call, R-121 | per instance |
| layouts          | `declaration_layout(instance)`       | size, alignment, field offsets, niche                        | per declared type |
| bodies           | `body_check(instance)`               | `CheckedBody` plus diagnostics                               | per instance     |
| expansion        | `expansion(declaration)`             | the uses of templates in it, what each matched, and their diagnostics | per declaration  |
| template copies  | `template_copy(copy)`                | a template's tree for one operand shape, shared by its uses  | per template and shape |
| macro code       | `macro_code(definition, target)`, P5 | a macro's native code under `out/cache/macros/`              | per definition   |
| lowering         | `function_ir(instance)`, a plain function inside `function_code` | `IrFunction`, never memoized; in a build the driver lowers each instance once into `ProgramIr`, One lowering in a build | per instance |
| whole program    | `call_graph`, `tagged(tag)`, checks, P5 | built from per-instance `callees` and per-file tag lists     | waits, R-015     |
| build loop       | `build_loop(program)`, P5            | `BuildJournal`                                               | one thread       |
| lowerable        | `declaration_lowers(declaration)`    | whether its file parsed and it duplicates none above it      | per declaration  |
| machine code     | `function_code(instance)`            | `CodeHash` of the IR lowered inline and the function's frame size, which mode and target join in the cache's key; objects into `out/cache/`, R-017 | per instance, objects per file |
| shader code      | `shader_code(entry)`                 | SPIR-V bytes, `gpu.spirv`'s value, R-090, R-093              | per entry        |
| link or patch    | outside salsa                        | ELF, PE, wasm, or patches to the agent                       | serial           |

The table holds the queries of the plan and those other text names; `crates/frontend/src/database.rs` lists every one. A
phase beside a name says when a query not written yet lands.

Sources are read with `read()` into the worker's buffer and appended once to the kept rows, never mapped, since an
editor truncating a mapped file mid-read raises `SIGBUS`; cold files are read from the executor's threads. An edit
re-reads the paths the watcher or the editor reported, Packages and the loader, and a text equal to the held one changes
nothing. The polling fallback of P4 finds changed files by (mtime, size, inode). A scope's directory is listed through
`FileSystem::entries`, never the `ignore` crate: the loader follows imports and the layout is fixed. Measured
2026-12-22: warm read and hash 3.8 GB/s per core; mmap 40% more CPU per 10 KB file; a cold 10k-file project 58 ms on 16
threads, 410 ms on one; xxh3 0.15 cycles per byte on 10 KB files, blake3 1.6 (design repo:
`experiments/bench-io/REPORT.md` 3).

Each instance has two back-end queries, `body_check` and `function_code`. `function_code` lowers to nya IR and hashes it
inline, so no IR is memoized and no back-end query reads an LRU-bounded result. `nya check` asks it for the frame size,
whose limit is an error, R-330, and for a form of a later phase the lowering meets. The hash is computed for the tests,
`nya watch` and the machine code cache of P4 alone, R-017. The check-only path that `nya lsp`, `meta.body` and the call
graph read lowers nothing. A build does not ask it: the driver lowers each instance once, below. Measured 2026-12-22 at
100k declarations (design repo: `experiments/bench-pipeline/REPORT.md` 3): against a memoized `function_ir` with an LRU,
one execution fewer per declaration, half the heap, and no LRU trap, where an evicted IR memo is rebuilt to verify an
unchanged `function_code`; one fused query saves 1.1 us more per declaration but makes an LSP open lower every body, 35%
more work.

### One lowering in a build

A build lowers each function once, in the driver, in this order, and reports what two lowerings reported:

1. Walk from the program's roots, R-197, on one thread, over the callees the checks found: it marks what is reached and
   places each generic instance with the function that reaches it first.
2. Lower every instance the program read, not only those the program reaches, R-197, in ranges on all threads, each into
   its worker's segment of `ProgramIr`.
3. Write the function's frame size and the phase that refused it, if one did, to the instance's row.
4. Cut the segment back to its mark if nothing reaches the instance.
5. Report from the rows: first the refused phase of the lowest index, which ends the run; then the errors of R-330's
   frame limit in file order, the missing `main`, the dumps, and the phase a checked value waits for.
6. Give the symbols their program-wide numbers in one serial pass over the sorted names, and join the segments by index.

So an unreached function's frame and refused phase are errors as before. The verifier of R-347 runs on each function
before step 4. A second lowering costs about 5,500 instructions a line, 6% of a build, an estimate. If the measurement
after the refactor's fifth wave shows a higher peak than the 1.18 GB of 2026-12-24 at 843k lines, a bounded number of
files stands between the lowering and code generation. What the modules of a build share must be known before the first
one is written, so a first lowering then keeps only the rows of that pass, the frame sizes and the phases, and each file
is lowered again at its turn.

### Trees and bodies

`SyntaxTree` follows Zig's AST. Tokens are two columns, `kinds`, a `TokenKind` of one byte each, and `starts`, `u32`.
Trivia tokens stay in the arrays, so the tree is lossless and `nya format` never refuses a file for a comment it cannot
place. A number literal is one token of R-262's wide shape, one byte-class test per byte as an identifier, and its exact
value is parsed once per distinct spelling, when the checker first needs it, and interned with the spelling. A name with
padding, R-122, is one token over all it is written with. A file that has one keeps its text without the padding beside
the columns, `joined`, with 8 bytes for each padding, and reads the text of a token there; for any other file that is
empty, so a text costs one look at a length more and no allocation. Nodes are four columns, `kinds`, one byte,
`main_token` and `last_token`, `u32`, a node's first and last significant token, and `data`, two `u32`, with
variable-length children in `extra`, a list being a `[start, end]` pair there: 17 bytes per node, the 13 measured below
and 4 for `last_token`, since an error node and a node's own closing tokens, `)`, `}` and `;`, lie past its last child,
so its end cannot be derived from its children. `named_items` holds the `field = name` items of patterns and literals, 8
bytes each, which the check of pattern names reads and `nya format`. A node is a `NodeIndex(u32)`. Node 0 is the root
and never a child, so 0 in a child slot means absent, and the one item walker never visits it. Nesting deeper than 256
is an error node, so the parser and every recursive walk of the tree are bounded; an error node never covers `Eof`.
Parsing a file allocates nothing: the columns of the tree and the parser's own lists, the indices of the significant
tokens and the one stack lists build on, lie in the job's scope, The memory system, which measured no faster than
vectors kept per thread and is taken for R-378, the two token columns sized from the byte count, about one token per 2.5
bytes and 32 more, the node columns and `extra` from the lexed token count. The compiler reads a tree, a file's or a
declaration's copy, through one borrowed view, `TreeView`. Doc comments attach to the declaration that follows them
through the token stream.

The tree is flat, with no pointer tree beside it, and `CheckedBody` below holds parallel arrays; rowan's green trees are
not used. The parser, the formatter, the documentation writer and the language server read one structure. A pass that
only folds bottom-up, the fold, constant evaluation or a `CheckedBody` build, may emit post-order arrays of its own;
they are never stored, since per-declaration queries and editing need random access to a subtree and in-place
replacement. Measured 2026-12-22 on 315k generated lines (design repo: `notes/2026-12-22-spikes/frontend.md`) against
the layouts of Villegas's "Data-Oriented Design for Mortals": the flat arrays cost 5 bytes per token, 13 per node and
about 5 per node in `extra`, about 190 bytes per source line, and scan their tags at 1 byte per node; a pointer tree, as
rowan's, costs 32 bytes per node, more to build than lexing and parsing together and 20 times slower to scan; a
post-order array costs 9 bytes per node and folds bottom-up 2 times faster.

The parser needs no types and no operator table. It keeps each operator chain flat, a list of operands and operators,
and opens a form at a leading word, `retry` in `retry 3 { send() }`: a name where the expression cannot go on is a word
and a `{` at depth zero a block, R-270. `file_precedence(file)` reads the group literal of `meta.precedence_groups` and
each operator's `@precedence` from the file's declaration copies, syntax only, and declares nothing for a file that did
not read or whose syntax error could have lost a declaration, one inside a function's body that swallowed none aside,
and `precedence_table(program)` joins every file's, firewalled so that only a change to an operator's head or a group
invalidates it. Operator declarations stand at top level and never come from a macro, so the table is never a fixed
point. `expression_fold(declaration)` folds the chains by the groups, matches forms and composite names, the longest
within one family, and reports adjacent operators with no path between their groups, R-269. A missing import or an
import cycle leaves the tree whole, and the language server keeps each file's last good table. `nya format`, R-004, and
the tree-sitter grammar, R-007, read the unfolded chain.

The parser never fails: it returns the tree and its diagnostics, rust-analyzer's rule. The tree-sitter grammar in
`editors/tree-sitter-nya/` is its differential fuzzing oracle, the method Zig used after its two parsers "did not agree
in many places".

`CheckedBody` stores one `TypeId` per expression in the parallel `types`, and in `converted` the type its place wants
where an implicit conversion applies, widening, a pointer read or an `@implicit` wrap, so the interpreter and the
lowering derive one conversion from the pair and neither re-derives an expected type. It keeps a trap site per
expression in `sites` and the instances the body calls in `callees`, and a name is resolved while its row is built, to a
local, a place or a callee's index. `meta.body`, R-244, reads this structure; the IR stays internal.

The rows are a tree over parallel arrays: an expression names its operands, a place or a block by index, lists are
ranges of one argument array, and every operand comes before its user. Storage is a `Place`: a local, a pointer's
pointee, a field of a place, a value held while a part of it is read, or a constant's bytes, which `&CONSTANT` names,
R-113, and which lower to a `const` of a layout holding the value alone, a read-only global. `Read`, `Address` and
`Assign` name a place; rows naming one place by the same index evaluate its operands once, at the first of them, which
is how a compound assignment evaluates its place once, R-116. The first of them runs before the others on every path. A
template's eager operand, R-268, is therefore held in one way: a local holds its value, or the pointer that leads to its
place, and each use of its name has rows of its own over that local. A block is a range of statements and an optional
value; a `break` or `continue` names its target by index. A local records whether it is mutable and whether its address
is taken, so the lowering gives only those a `local`. An expression whose operand ended the path, R-060, is not lowered.
An operation that can trap records its R-121 token as an offset in the declaration's copy; the driver turns it into a
line and column after lowering, and the IR hash reads only the offset, so moving a function changes neither its body nor
its hash. A call from outside the library of its `(_[_])` or `(_[_] = _)` is lowered as the callee's body in its place,
with the bodies of what it calls there that reach a trap or are one `return`, each row at the call's site, so the
trap names the program's line, R-121; the caller's hash then holds those bodies. In nya IR a place is a `ptr` and an
aggregate a value of its layout, which only a `const`, a parameter, a call, an `_overflow` row or a `load` of a place
gives: calls, `return` and `copy` take the value, never the place, and no later write to the place reaches it. Codegen
holds the value as the address of bytes of its own. A block argument carries scalars and pointers, and an aggregate
joining several paths is copied into one slot on each and loaded where they join.

Values that are never needed at once share a stack slot of their size and alignment, so a frame grows with what is
held at one time and not with the number of calls, literals and reads, R-330. `FrameScratch::shared` of `ir/frame.rs`
finds the slots from the control flow graph: a value is needed from the instruction that gives it to its last use and
along every path from a use back to the instruction that gives it, loops included, so a value read in a loop is needed
in the whole loop. A place whose address goes where no operand shows what is done with it is needed until its lifetime
ends, which the lowering writes into `extra` from `IrFunction::lifetimes_start`: the end of its block for the slots of
a `let`, R-327, and the end of the statement for a temporary's. A `local` holds nothing before its first write. A
value copied whole from one that is needed no longer takes that one's slot, and the copy moves nothing. A debug build
uses these slots. LLVM shares slots itself at `-O2`, so an optimized build keeps one for each value, but where those
pass the bound of a frame it takes the shared ones too. `frame_bytes` counts the shared slots. A hash reads the
lifetimes, since they change the slots. The lists that finding them works in are cut from one `u32` list a worker
keeps from one function to the next, with a few typed ones, and the lowering keeps its two lists of lifetimes in the
same way: the count of a frame past the bound, which the lowering asks for, finds it in that same scratch, so a
function adds no call to the allocator for them, and a worker adds the few of its first function, which
`calls_per_worker_max` holds.

- [ ] **R-380** An expression, binding or import that failed has the type `Error`. `Error` is compatible with every
      type, every rule that meets it reports nothing, and the flow checks, a missing `return` or a `break` outside a
      loop, skip a body whose block is an error node. A failed import binds each name it would give to `Error` and is
      reported once per path; a read that failed is that one diagnostic, carrying the OS error. A fold error leaves its
      chain an error node the checker does not type again. So one mistake gives one diagnostic: a golden test per
      known cascade, an unknown name read five times on one line, a fold error then typed, a non-block body, a
      missing import's names, holds each to one diagnostic. P2, with the golden suite.

`expansion(declaration)` keeps for each use of a template what it matched. `template_copy`, interned by template and
operand shape, holds the template's tree, which its uses share, and `expanded_build` writes the declaration's core tree
for each reader and is never stored, so an edit of a template expands its uses again and any other edit only its own
uses. A template, a macro whose body is one `quote`, needs no interpreter, R-268; `if`, `while` and `for` from
`language/core` take this path. A macro's expansion, P5, is keyed by its code key, R-345, and its input's hash, so an
edit of a macro or of any helper it reaches expands its uses again. A desugaring tag on each expanded node reaches the
IR and the diagnostics, so an error names the `if let` or `for` as written, R-272. A template that needs itself is found
over the templates its quote uses, `template_needs`, before any use of it expands, and a macro's expansion that does,
P5, is salsa's `cycle_result`; both are R-198's error. Each expansion carries a span origin table, parallel arrays
recording for every token whether it came from an operand, with the user's span, or from the template, with the
definition's span and the expansion id; diagnostics, `DILocation.inlinedAt`, go to definition, rename and hover read it,
R-273. Hygiene has the semantics of scope sets, R-271, held as rustc holds them: each identifier carries one interned
`SyntaxContext`, a chain of expansion marks, and a name resolves by stripping marks to the binding it was written
beside, which suffices because a template binds nothing its caller sees. Full scope sets stay only for `meta.name` and
the syntax parameter map per expansion that binds `current_loop`, `break` and `continue`. A template's copy is shared
until the checker types it; the hygiene fuzz target compares the resolver with a reference scope-set resolver.

### Interned ids and arenas

| id              | width | interned by                         | stable key used for any ordering |
| :-------------- | :---- | :---------------------------------- | :------------------------------- |
| `NameId`        | u32   | sharded interner in `crates/harness/src/intern.rs`, each shard keeping every name's hash beside it, behind a per-thread cache kept across files; names in append-only chunks of doubling size that never move, their bytes in append-only text, a read two acquire loads and no lock | the string |
| `PathId`        | u32   | the interner of `NameId`, with ids of its own | the path, compared by components |
| `FileId`        | u32   | salsa, a `SourceFile`: a source input, or one interned with the arguments of its scope line | the path, then the arguments as its symbols write them |
| `DeclarationId` | u32   | salsa, the immortal adapter below   | its file, the function whose body declares it, its name, for a function its signature syntax hash, for a declaration of `std/` its name's hash, and its ordinal among equals; ordered by path, name, signature and ordinal |
| `TypeId`        | u32   | hash-consed pool in `crates/harness/src/intern.rs`, the interner of `NameId`, interned lock-free, never behind a mutex | canonical type key |
| `TypeList`, `OffsetsId` | u32 | `ListPool` in `crates/harness/src/intern.rs`, one append-only pool of lists of types, integers and arguments; equal lists have one id | the keys of its items |
| `InstanceId`    | u32   | salsa, the immortal adapter below   | symbol plus canonical arguments  |
| `AllocationId`  | u32   | per evaluation                      | creation step in that evaluation |
| `TemplateCopyIndex` | u32 | salsa, the immortal adapter below   | template plus operand shape      |
| `InvocationId`  | u32   | salsa, the immortal adapter below   | instance plus arguments          |
| `ExpansionId`, P5 | u32 | salsa, the immortal adapter below   | macro code key plus input hash   |
| `ScopeSetId`, P5 | u32  | interned per expansion step         | creation order in its expansion, never its value |

A salsa-interned kind is `#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = ...)]` over a u32 adapter,
its fields `#[returns(copy)]`: `salsa::Id` is 8 bytes, a u32 index and a u32 generation, and in an interner that never
collects the generation stays 0, asserted, so the index is the id. Measured 2026-12-22 (design repo:
`experiments/bench-data/REPORT.md` 3 and 4): our name interner costs 366 instructions per source line over parsing, 2.7
times fewer than salsa interning or a per-file map, and a deterministic merge in file order costs 224 per line on one
core and is not used; salsa's interned storage costs 37% more instructions than our pool in the type relation, an
ingredient lookup per `data(id)`, and a structural type 25 times the memory and 80 times the cycles per compare.

A reader never locks: a `Vec` that grows moves, so names live in chunks of doubling size, each taken once and never
moved, and their bytes in append-only text, a `Span` of The memory system that is not moved either. The `&str` a read
returns borrows the interner: a slot holds where its name's bytes lie, copied once on the shard miss inserting the name,
with no allocation per name, so a name lives as long as its interner, immortal for the session as every interned kind
is, and is freed with it, however many sessions a process runs. The interner's memory in the budget table of R-003
counts its shards' tables, its chunks, the names' bytes and the thread caches serving it. `cargo xtask ci full` gates
the parallel parse speedup at 8 threads as `speedup_8` in `benches/budgets.toml`, written by its first run on the
reference machine less 10% and ratcheted as instruction budgets are. Measured 2026-12-22 on 110k lines (design repo:
`experiments/mini-a/`): `RwLock` reads made parsing 132 ms on 8 threads against 148 ms on one; never-moving chunks took
29 ms, 4.5 times faster, 3.6 times the one-thread speed; another frontend with an `RwLock` beside its shards scaled 1.9
times on 8 cores.

The `TypeId` pool interns lock-free as well, since the checker interns from every thread: a type's key is hashed once,
its slot in a hash trie claimed by compare-and-swap, its node in the same never-moving chunks, and a thread losing the
race takes the winner's id. A key is its node's bytes and owns no other memory, so the pool's nodes are all it holds,
R-003: a function type names its parameters as a `TypeList`, so finding a type that is there allocates nothing. Measured
2026-12-22 (design repo: `experiments/types-impl/REPORT.md`): one mutex on insert cost 7% more instructions per function
at 8 threads, but 30 ms of CPU summed against 7.2 ms on one thread, 4 times, all contention.

A `const`-bound struct's canonical type key is its declaration's stable symbol and its arguments' canonical encoding,
R-311; an anonymous struct's is its fields in order, each its name, its type's key and whatever else it carries,
default, marks, tags and `///` text, R-213, R-311, by name bytes and never by `NameId`, so every place that writes one
struct, and every `.{ ... }` literal given to a `$T` parameter with those fields, R-102, interns to one `TypeId`. A type
a function body builds as a value has R-071's key instead.

A second declaration whose stable key equals another's is the error of R-186, naming both; it gets an id keyed by its
ordinal among equals and runs no query past its summary, so its diagnostics land at its own span. Overloads share a
name, so (scope, name) alone is no key, and (file, name) gave the second declaration no key at all.

Interned ids are allocated first come, first served, so their values differ between runs with different thread
timing. No id type implements `Ord`, and no output is ever sorted or hashed by an id value; `salsa::Id` is `Ord` and is
reached only inside the adapter. Every message, symbol table, section and diagnostic list is ordered by its stable key.
This one rule makes salsa's id assignment harmless. Measured 2026-12-22: raw `NameId`s differed in 129 of 130 schedules
and raw `InstanceId`s in every position across thread counts, while every output digest stayed equal (design repo:
`notes/2026-12-22-spikes/frontend.md`, `notes/2026-12-22-spikes/salsa.md`).

Instance keys are canonicalized before interning: phantom parameters erased, R-048, and types replaced by their layout
class, so R-085's sharing happens at the key, where rustc's abandoned polymorphization showed it must.

An interned key holds ids alone, never a list or a text of its own: an instance's key is 8 bytes, its declaration and
its `TypeList`. The arguments of a scope line are the one exception, *Scope parameters*: a program has few such lists,
and every other key names their file by its id.

### The memory system

No stage allocates per item, R-378. Four types hold many items, and nothing else in the compiler does:

| holder | it lives | it is for |
| :----- | :------- | :-------- |
| `Column<'scratch, T>` | until its scope ends | all work inside a query or a job |
| `Rows<(A, B, ..)>` | until its last handle is dropped | what a query returns or a table keeps |
| `OwnedColumn<T>` | as long as its owner, a worker or a build | the output of a build, never one per file or function |
| `Span` | as long as its owner | raw units: the text of names, the trace rings, a large evaluation |

All of their `unsafe` stands in `crates/nya_native/src/memory.rs`, and LLVM's arena in `llvm_arena.rs` and
`llvm_arena.cpp` beside it. Miri runs
over the tests of `memory.rs`, a model test compares it with `Vec`, and the file's own unit tests fill a freed unit and
the scratch of an ended scope with a pattern; the tests of other crates do not. A simulated platform patterns the first
line of each unit it hands out.

**The block.** 1 GB of address space, reserved with `mmap` and `MAP_NORESERVE` at the first take and backed by the
system on first use, so a small program, a test run of many compilers and the language server hold only what they touch.
It is handed out in units of 64 KiB, the lowest free one first, and taking or returning a unit calls no allocator. It is
no limit: another block follows when it is full, and a reservation the machine refuses is halved down to 64 MiB before
it counts as refused. A take above 256 MiB, each trace ring, 33 MiB a thread, and a constant evaluation above 64 MiB
have a mapping of their own. A `Platform` owns one `Memory`, so a process has one block however many databases it opens,
as the language server and `nya fix` do. A simulated platform makes its own, with its own `Budget`, or tests running
side by side would move the take at which a seed refuses. Once it is reseeded, each thread gives back the span its
scratch kept and asks for it again, so that the new seed's refusals are met, as on a new platform if no other thread
holds units. A `Memory` of the process serves only a thread without a platform, a unit test that calls `Database::new`.

**Growth.** Each holder's first reservation is sized from its input, so a program of up to 10,000 lines grows none of
them. From 50,000 lines on an arena or a column may grow at most twice in a build, each time by a larger reservation
than the one before, and between the two sizes at most once. The gate `reservation` counts the growths at the sizes. A
`Memory` counts, for the scratch and for the owned columns of all threads, a refused growth among them, the sum of the
growths and the most that one column had. A sum of zero shows that nothing grew, and a most of two that no column grew
three times. Neither names the column, nor tells whether one column grew twice or each of two once, and a column made
anew for each item counts anew, so the sum is held to a bound too. This is the one middle ground between a fixed
reservation and a growing one; an allocation per item stays forbidden at every size.

**Scratch.** `scratch_with(|scratch| ..)` opens a scope of the thread's arena and resets it to its mark at the end. It
takes a closure, so nothing of the scope leaves it, and a query asked inside a query opens a scope above its caller's. A
thread's first span is 1 MiB. Rows in scratch may borrow the database. State kept over many items is an outer scope,
with an inner one for each item. Its columns are made before the first item, with the room they need: what an item's
scope takes for the outer one lies above the item's own rows, which then stay until the outer scope ends. Rejected:
slots of vectors kept per thread, which would allocate for each depth of a query chain, 10 000 deep at the worst.

**Kept answers.** `Rows` is a handle of 8 bytes to one immutable block, which holds its count and typed columns, so
nothing is decoded. One `append` writes it when a query ends, under the lock of the worker's own lane and never across a
query. Two are equal by content, so salsa backdates an unchanged answer. Units lie apart by how long their content
lives, a file, a declaration or the session. The last handle gives the bytes back, and there is no collection pass.

**LLVM.** LLVM is not patched and still calls `malloc`. The C `malloc` family is defined in `llvm_arena.cpp` and answers
from an arena between the start and the end of a module's part, which is reset when the part ends; every other call goes
to glibc under its internal names. Its slices of 256 MiB lie in one range apart from the block, so `free` knows its
memory by one comparison. There are as many as the run has workers, `-compiler_threads` or the host's count, and one for
the calling thread, twice that under `protect`: 8.25 GiB of address space at 32 threads and 64 GiB at the 255 that
`-compiler_threads` allows, reserved and not used. The first part reserves them, so a command that generates no code
does without. They are taken only where twice as much could be mapped, so that a limit leaves the rest of the build as
much; where the machine refuses, half as many are asked for, down to those of one thread. A thread that finds no slice
runs its part on the system's allocator and is counted, `no_slice`, and the gate wants 0. A full slice spills to the
system's allocator, which gives the alignment asked for, `spilled_calls`. The target machine is made once inside a
slice, and its image, only the bytes in use, is copied back after each reset. What LLVM makes once and keeps, statics,
`pthread_once` and thread-local destructors, goes to the normal allocator through three doors that pause the arena,
counted as `guards`, `once_calls` and `thread_exits`; LLVM's two pass timer groups have no door and are made before the
first arena opens. ORC gets finished objects, never a module of IR, which its compile layer would compile outside a
part.

Only a binary that asks for the arena has it, since its `malloc` answers every call of the process and costs a binary
that does not use it a tenth or more of the instructions of its allocator-heavy benches. `llvm_arena.cpp` is the one
member of an archive that no Rust symbol names: `crates/nya` links it by a `-u` of its table, `nya_arena_functions`,
from its build script, as do the unit tests of `nya_native` under its `arena` feature; every other binary, the benches
among them, has glibc's `malloc` unchanged. Rust finds the table by `dlsym`, so a binary without it runs every part on
the system's allocator. `crates/nya`'s `main` prepares the arena with `arena_prepare`, and the backend turns it on
before the first parts go to the workers: its Rust allocator is mimalloc, and a block of Rust's made during a part would
lie in its slice, so the fuzz builds under AddressSanitizer never have the arena, and the unit tests that run a part do
so over glibc's internal names, `GlibcAllocator`. The words of `NYA_LLVM_ARENA` choose how it runs: `off` leaves LLVM on
the system's allocator, `protect` makes a closed slice unreadable until its next turn and aborts on the free or the
realloc of a block that outlived its part, `forget` leaves LLVM's teardown undone, `stats` prints the counters to
standard error at the end. Any other word is named on standard error, exit 2.

Its counters are events as every stage's are, Observability: after each build `nya` adds what the arena counted to the
trace as the counters `arena.parts`, `arena.slices`, `arena.no_slice`, `arena.spilled_calls`, `arena.spilled_bytes`,
`arena.foreign_frees`, `arena.foreign_reallocs`, `arena.peak_pages`, `arena.images`, `arena.image_bytes`,
`arena.guards`, `arena.once_calls`, `arena.thread_exits` and `arena.refused`, and logs `codegen.arena` at `warn` where a
part found no slice, spilled, freed or grew a block of a part that was over, or the arena was refused. `nya` also prints
a line to standard error at its end when not one thread's slices were had, and the run went on over the system's
allocator. `nya query compiler-stats`, P2, reads the same counters from the trace. A free of a block that lies past what
its slice has taken is one of an earlier part of the slice and is counted as `foreign_frees` and dropped, in a build
without `protect` too; one that lies inside what the part has taken since is not told from its own, which `protect`
catches by making the slice unreadable between parts, and which the corpus test holds absent. The counters are one
struct, `ArenaCounts`, of named fields in `arena_counts.rs`, which the C++ side fills whole with what each gained since
the last call: `build.rs` tells the C++ compiler the struct's size and a `static_assert` holds its own to it, so a
counter added on one side only does not compile, and the order of the fields is held by a unit test, which asks the C++
side for the offset of each counter by name and compares it with `offset_of!` of the Rust field, so a swap fails even
among counters that stay 0; the corpus test takes the names to compare from the line `stats` prints.

A thread-local object that LLVM made inside a part would keep a block of its slice past the reset, and its destructor's
registration passes the third door, counted as `thread_exits`: the corpus test holds that count 0, so LLVM makes none
while a part runs, and a version of it that did would fail the test. A thread-local of Rust's with a destructor that is
first touched while a part runs passes the same door, so a part's scratch is taken before the part opens.

Tests: the arena's calls over random sizes and alignments, a pointer that survives a reset being unreadable, a function
static made once by a hundred jobs, and a worker that changes targets and writes the objects of a thread that does
nothing else, as unit tests of `nya_native`, whose slices are sized from the threads libtest runs; that a binary which
does not name the table, `tests/backend`, has no arena and cannot turn it on; and a generated corpus built by the real
`nya` in `debug` and `release` with the arena off, on, protected and without the teardown, which must give one
executable byte for byte, with no part short of a slice, no block freed after its part, no thread-local object made in a
part, and the arena's counters in the trace equal to those `stats` prints,
`r378_build_is_byte_equal_with_llvm_arena_on_off_protected_and_without_teardown`.

The arena lands with LLVM's own teardown kept: what LLVM frees today it still frees. The test above holds that the
output without it, `forget`, is equal byte for byte, and the spike measured that leaving it out saves about one more
point of the build's instructions in `debug`; the teardown goes when the designer takes it, R-378. The spike came first
and its output was equal; had it failed, LLVM would keep `mimalloc`, through the crate's `override` feature, and join
the exemptions below by name.

**What stays with the allocator**, exempt from R-378 by name, each with a counted row of its own that only falls:

- salsa, which stays unpatched, its keys, memos and dependency edges;
- the entries of a directory listing and the arguments of a child process, which the standard library allocates;
- the messages a client sends the language server, read by its protocol crate;
- clang, once in process for a build with C imports and once for each header under `nya bind`, and from P8 lld, a
  process of its own until then. Our own calls around clang are not exempt.

The reserved hash tables of the session's interners stay with it too, and are counted. The rows of real errors are not
exempt; they are the last thing the refactor changes. After LLVM's arena has run for a while it is tried around the one
call of `nya_c_abi_classify`, and if that holds, clang's exemption shrinks to `nya bind`.

**A large evaluation.** A constant evaluation that passes 64 MiB moves to a mapping of its own, up to its budget of 1
GB, Speed and memory budgets. While all threads evaluate ahead, Checking on all threads, only one may be that large: a
second is given up and evaluated again by the serial walk. No evaluation ever waits for another's memory, since the
thread that holds it could wait in salsa for the one that wants it, and nothing would break the circle. The permit is a
flag that is taken or found taken, `LargePermit`, in the reports and the lowering too. An evaluation inside
another one of its thread needs no second permit. On one thread and in the language server each takes its mapping
without a permit.

**Depth.** A recursion stays where its depth is bounded and a test holds the bound, as the parser's 256 levels are. A
depth that the input decides is a loop over a stack of its own, in the scratch of its scope.

**When the machine refuses memory** the check or build ends in an internal error that names the bytes asked for and
those held, exit 4, Failure modes 9. The refusal unwinds as a crash does and is never kept as a constant's value. The
language server ends that check alone and answers the next request. LLVM's arena never unwinds through C++: it falls
back to the system's allocator. An evaluation over its own budget is the program's error, Failure modes 5.

Rust's own allocator must not unwind, so `nya` holds reserves behind it, `crates/nya_native/src/reserve.rs`. A refused
call of the compiler's work is answered from 8 MiB, and the thread's next probe raises the refusal where a panic may be
raised, inside a `catch` of that work. A call too large for it stays refused, as do those of LLVM, clang and glibc, and
most of their callers end the process by an `abort`. So each thread keeps the bytes of its last such call, of either
allocator, and the signal handler hands them over with the signal: the report of a `SIGABRT` names them as what it was
refused, and that of another signal says that it came after them, since clang uses some blocks without a look at whether
they were given. They are dropped where a part or a call of clang begins, where the refused work ends and where LLVM's
arena aborts by itself, so that no abort is named after memory that another thread, an earlier part or an earlier call
was refused. A refusal that LLVM outlived earlier in the same part or call may still be named, as that of a
`std::stable_sort` which does without its buffer. A file that the refused memory was for ends the work that reads it
like any refusal, never as an unreadable one; a pipe, which has no length, is named by the bytes of the call. `nya lsp`
must outlive a call too large as well: once its threads run it maps up to 256 MiB more, halved down to 16 MiB, and only
what the machine gives twice. A message of a client that it has no memory for is skipped and answered as an error, under
the request's id where that stands in its first 4 KiB before its parameters and else under `null`. Where it would have
opened or changed a document, that document is closed until the client opens it again, since a later edit of a range
would land in the wrong place, and shows the reason until then. Of the files that a message changed each is read by
itself, so a refused one says so and the others take their texts. A load that is refused shows it at the root of its
program alone, and the other programs answer on. An update that stops elsewhere, refused memory or by a panic, ends
every program and says so at each open document. The next message first takes the changes that were left. In a program
whose load, check or request was refused, and in no other, it begins a revision, loads again what did not load and
checks the files again, so one refusal is gone from what the client shows with the next message and a program that stays
refused ends no request of another. A refused request has its error for an answer and is not run again. A request that
finds the update refused again is answered with that error, so none is answered from the texts before. What a crash
report allocates comes from 24 MiB of its own, then from those of the server. It copies the last 4,096 events of all
threads and the last 1 MiB of their texts and nothing else of the rings. Where the reserves have no 8 MiB left, or its
bytes do not fit, no report is written: the message says so, the command ends with exit 4 and the server goes on. Where
even the message finds no memory, or the report hangs, one fixed line goes to standard error by `write(2)` and the
process ends with exit 4. A trace ring is made while no lock is held, and a thread refused one records nothing in that
session and asks once: the trace says how many threads, 256 at most, `threads_not_recorded`.

**The language server** gives the pages of free units back to the system when idle. It renews its database only if the
seeded long session shows it holding more than twice what is alive plus 64 MiB.

### What the queries keep

The grain is one answer for each declaration and each instance. The work comes in batches, Parallelism, and the memory
is shared, but never the answer. One answer for a file's bodies would report cycles the program does not have, R-198,
since two functions that never call each other would share a query, and an edit would check the whole file, estimated at
9.5 ms against 0.16 ms for the one body.

| answer | form |
| :----- | :--- |
| source text | `Rows<(u8,)>` |
| `file_syntax` | the summary, the diagnostics and the copies of the declarations, from one parse in scratch; `file_summary`, `scope_declarations`, `declaration_syntax` and `file_diagnostics` are thin queries that each pass one part on, so an edit stops where its part is equal |
| whole tree | from a pool, for the formatter, the dumps and the language server alone |
| signature | rows with ranges into them, its tree copied without the body |
| `CheckedBody` | 24 bytes: one block of 19 typed columns, the diagnostics, nothing for a clean body, and flags; a row is 12 to 20 bytes, and types, conversions and sites are columns of their own |
| `LiveBody` | the decided switches and the callees left, laid over the body; not asked for a body without a `switch`, and its callees read through `live_callees(instance)` alone, which gives the body's own where there is no overlay |
| layout | 16 bytes by value, its offsets an `OffsetsId` |
| constant | up to 16 bytes in the value itself, else `Rows`; a function's bytecode is one block |
| diagnostics | rows of 28 bytes with ranges of labels, notes and edits |

Answers are borrowed, `returns(ref)`. A `Rows` is cloned only to be stored in another answer or to outlive a change of
the database, since a count that every thread raises is the first thing that stops them from scaling. A query that would
say nothing is not asked: no fold without a chain, no `LiveBody` without a `switch`.

What one stage hands the next inside a build is borrowed too. `FunctionInput` borrows the checked bodies and the
constant data and has its own columns in the item's scope. An `InstanceRow` holds an instance's symbol, result and
flags, made once per build. `ProgramIr` holds the functions, nya IR. The writers of LLVM IR, SPIR-V and the bindings
read views alone, `ModuleRef`, `FunctionRef`, `BodyView` and `TreeView`.

A lookup by equality is a `RowTable`, open addressing over rows in scratch. It has no iterator, so its order reaches no
output. Where an order is visible, the rows are sorted. A set of dense ids is an array of bits. `hashbrown` stands only
inside the session's interners. The maps the refactor has not replaced yet are `rustc_hash::FxHashMap`, which has no
random seed; clippy forbids the randomly seeded `HashMap` and `HashSet`, Deterministic simulation with seeds and faults.
A key packing two ids puts the varying one in the low bits, since Fx clusters keys differing only in their high 32 bits.
Measured 2026-12-22 against foldhash, ahash, wyhash, gxhash and SipHash: Fx and foldhash-fast within 9% of each other
and fastest, Fx a bijection on dense u32 ids (design repo: `experiments/bench-data/REPORT.md` 2). A table that outlives
its query would hide a read from salsa, so a table is cleared with its scope.

### Packages and the loader

A dependency is a git repository vendored once under the root's `vendor/<host>/<path>`, a submodule of the root pinned
by commit inside a git repository, and outside one a read-only checkout in a per-user cache keyed by repository and
commit, R-286, R-291. `scope "github.com/someone/thing/parse"` reads `vendor/github.com/someone/thing/parse.nl`. There
is no registry, no lock file beside git and no version solver: the root's import of a repository decides its commit for
the whole program. The path in `scope "..."` is a string literal, so the import graph comes from syntax alone, R-024,
before any checking. The loader is a fixpoint over the database: it sets the root as an input, reads `file_summary` for
its imports, or `file_outline` of a file of `std/` or `language/`, adds each new file as an input and repeats until no
import is new. Every import of a project's own file is followed; one in a file of `std/` or `language/` is followed once
a declaration that the program reaches there names it, and one whose scope declares free operators, foreign attachments,
`@implicit` conversions or literal functions is followed with the file that states it, until a dated entry narrows that,
R-258. So each file parses once, in `file_syntax`, and the loader parses nothing itself. An edit re-reads only the paths
the watcher reported and runs the fixpoint again only when a summary's imports or a directory's listing changed:
`Loaded::refresh` lists the directories anew, reads what the database does not hold and drops what no import leads to
any more, and each import's path is a query of its own, so what names neither the directory nor the file executes
nothing. Measured 2026-12-22 (design repo: `experiments/mini-a/`, `experiments/mini-b/`): a loader parsing on its own
took 100 of 250 ms wall at 109k lines and read at 110 MB/s, and re-reading every file cost 13 to 15 ms per save at 55k
lines against 0.5 ms for the notified paths. Which project a file belongs to and which files a project has is
`crates/frontend/src/project.rs`'s to say and no other code's, R-442. Every command that loads the graph but the
language server fetches what is missing before checking starts: `crates/frontend/src/loader.rs` walks the imports, keys
each repository by its lowercased host and the path the remote reports, and for each one missing under `vendor/` fetches
the one commit through `gix` over `rustls`, shallow, behind the `GitRemote` trait of `crates/harness`, so the simulated
build serves a seeded remote and a compile still replays from its seed. An `@` that disagrees with the submodule's
recorded commit fails the load; only `nya update` moves it. `gix` only fetches: `crates/frontend/src/checkout.rs` writes
the working tree from the tree object, refusing what R-292 refuses before anything reaches disk, which `gix`'s own
checkout would not, and writes `.gitmodules` and the gitlink itself, about 1k lines under scopes, modules and packages,
since `gix` has no submodule editing. The fetch names `HEAD`, a full ref or a full commit id, all `gix`'s
`with_revision` accepts; the user's credential helpers are read by copying only `credential.*` from the user's git
config into an isolated open, so no other git config applies. The language server reads what is there and reports a
missing repository, R-081. A failed fetch leaves no partial clone and is a diagnostic at the import, Failure modes.

### Source layout

The compiler is a Cargo workspace of as many crates as have a real boundary: `crates/harness` (simulation, executor,
interners, tracing, logger and counters, crash funnel), `crates/frontend` (loading, parsing, names, types, the
interpreter), `crates/backend` (nya IR, lowering to LLVM and SPIR-V, linking, hot reload, the debug adapter),
`crates/lsp`, `crates/documentation`, `crates/cli`, `crates/nya`, the `nya` binary, and `crates/fuzz` (generator, model,
mutator, reducer and every fuzz target's body in `targets.rs`), each tool depending only on what it reads.
`crates/nya_native` beside them is the only crate where `unsafe_code` is allowed: the safe LLVM facade over `inkwell`,
`llvm_sys::orc2` and the C++ shims for ORC's out-of-process executor control and `lldMain`, clang for C sources, the
signal handler, the four holders and LLVM's arena of The memory system, the counter of allocator calls,
`harness::meter`, and, behind its `tree_sitter` feature, the loader of the tree-sitter grammar's C parser, R-007; its
LLVM parts stand behind a feature of their own, so a build that needs only the loader links no LLVM; every other crate
is `unsafe_code = "forbid"`, and `crates/backend` reaches LLVM only through that facade. No other crate names an LLVM
type, `inkwell` and `llvm_sys` included, which a CI check over `crates/` holds from P1a, so the facade is the whole diff
of an LLVM upgrade. ORC's executor side, which maps memory, applies relocations and runs wrapper calls inside the
program, is `std/hot`, written in nya and speaking ORC's simple remote executor protocol, so a program links no LLVM,
R-011; its safe points, slot swap and token check are nya from P4, and until P10 its memory mapping and relocation are
LLVM's `OrcTargetProcess`, Hot reload (compiler side). Each crate holds one file per stage, listed under The toolchain
repository, in File system structure. The simulation driver is the `nya-sim` binary of `crates/cli`, behind the
`simulation` feature. `crates/cli` is a library, `src/lib.rs`, with `cli::run(arguments, &Platform) -> u8` over the
traits of `sim.rs`, which `crates/nya/src/main.rs`, as `process_run`, and `bin/nya-sim.rs` call; `crates/nya` is that
binary and the build script recording R-010's metadata, a package nothing depends on, so a commit links it alone again;
tests drive the compiler through `cli::run` in process, real or simulated. A test that needs the process itself, an exit
code from a panic or a built executable run, spawns `target/<profile>/nya` through `Processes`, which `cargo xtask ci
fast` builds first in the profile `test` and `cargo xtask ci full` with `--release`, and finds it through `NYA_BIN`;
such a test's target runs in release too, PROJECT_SPEC, Development. `Platform`, in `crates/harness/src/sim.rs`, is a
`Clone` struct of one `Arc<dyn Trait + Send + Sync>` per trait of Deterministic simulation's table but the executor,
`files`, `clock`, `git`, `processes`, `environment`, `sockets`, `agent`, `console` and `entropy`, each field joining
with its trait and its first user, the seed, whether it is simulated, its fault points and live invariants, and the
`Memory` of The memory system, which holds the `Budget`; a job and the database each hold a clone. The simulated
implementations, which run on the `SimulatedExecutor`'s one thread, keep their state behind a `Mutex` for the bound. The
executor is no field: `cli::run` builds it after parsing its flags, a `SimulatedExecutor` seeded by `-compiler_seed`
when that flag is given, else by the platform's seed when the platform is simulated, else a `ThreadExecutor` of
`-compiler_threads` workers, the `Environment`'s thread count by default. `Platform::real()` builds the real
implementations, and `Platform::simulated(seed, faults)` the seeded ones, both returning an owned platform. `main.rs`
calls `cli::process_run` on `Platform::real()`, which reads its arguments through `Environment`, and `nya-sim` and the
tests pass `cli::run` the simulated one; the editor and debugger connections are opened by their commands, never held in
it. A test that spawns `nya` with `NYA_BIN` unset fails naming the variable and `cargo xtask test <target>`, which
builds `nya` and sets it.

The compiler's own builds have two profiles in `Cargo.toml`. Development, `dev`, is built for compile time and link
speed: `incremental`, `codegen-units = 256`, `split-debuginfo = "unpacked"`, `debug = "line-tables-only"` for workspace
crates, `opt-level = 1` and `debug = false` for dependencies, `opt-level = 3` for build scripts and proc macros through
`build-override`, and no `-Zthreads`; `test` inherits it at `opt-level = 1`, keeping debug assertions and overflow
checks. `release` is built for the compiler's own speed: `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `panic =
"unwind"` for the crash funnel, `debug = "line-tables-only"` for crash reports, and no `target-cpu=native`. A run time
assertion or an explicit overflow check of the compiler stays in `release` where it costs no row of
`benches/budgets.toml` more than 1% of its instructions; any other runs in the debug and fuzz builds and, behind the
`simulation` feature, in `nya-sim`. So `release` checks the arithmetic of `cli` and `nya_native` for overflow, and not
that of the other crates. The IR verifier runs where R-347 says. `.cargo/config.toml` links both through clang 23.1.7
driving mold, `linker = "clang"` and `-Clink-arg=-fuse-ld=mold`, both from the devenv, Dependencies; the programs `nya`
builds still link through lld 23.1.7, R-011. Measured 2026-12-22 on a skeleton of the workspace with its dependencies
(design repo: `notes/2026-12-22-spikes/tooling.md`): a one-crate edit plus link 0.5 to 0.7 s with lld or mold, 1.8 s
with debug info in dependencies; `-Zthreads=8` made the cold build 58% slower; the cold build takes 52 s, rspirv,
`aws-lc-sys` and `salsa-macros` its slowest units. Measured 2026-12-22 on the week 1 workspace: the tests build and run
in 11.0 s at `opt-level = 1` against 17.1 s at 0; `release` builds clean in 6.87 s and after an edit in 3.22 s with fat
LTO against 1.90 s with thin, and fat is kept. Cranelift for the compiler's own builds is untested.

## Incremental model and queries

Salsa inputs are `SourceInput { path, text }`, `SourceDirectory { path, held }` for R-021, `EmbeddedFile { key, content
}` for R-105, the calling directory and the path as written with the bytes or why there are none, and the singleton
`Program`: the files, directories and embedded files, the layout and the roots. Beside them stand singletons for the
precedence held, the names noted, the shipped libraries, the installed lowering, the shader compiler of the back end,
the name interner, the type pool and the trees kept. `BuildOptions` joins with `build.nl`, P5. A text's durability is
high for `std`, medium for `vendor/` and low for project files, and high for the file set, which an edit of a text never
writes and a lookup in `std` reads, so a query whose texts are all `std`'s is verified in O(1) after a project edit.
What is never written again, every path, the layout, the name interner and the type pool, is of `NEVER_CHANGE`
durability, whose reads salsa does not record. A query over the whole program still visits each `std` memo once.
rust-analyzer paid 300 ms per edit before it had durability. Such a query takes the one `Program` as its key, never no
argument, for which salsa would build an interner per query and database.

There are no textual includes: each file, `.ni` included, parses once. Signatures are explicit and inference stays
inside a body, so a body checks on its own once the signatures it calls are known, and recursion needs no fixed point.
Imports may cycle, R-024: names resolve on demand, so two files that call each other need no order, and only a value,
type or expansion that needs itself is a cycle, R-198.

Function bodies have no dependants, Zig's property, but for an index operator of the library and what it calls there,
whose bodies stand in their callers' code, `index_input`. A body edit runs `file_syntax`; `file_summary` and every
`declaration_syntax` of the file re-execute, and all but one compare equal and are backdated. Only that function's
`body_check` and `function_code` re-execute, the path R-016 budgets. No query below `declaration_syntax` reads
`file_syntax`, the firewall that keeps the edit local.

A declaration is held once. `file_syntax` parses in scratch and keeps the copies, no tree of the file; `file_parse`, the
whole tree, is asked by the formatter, the dumps and the language server alone and kept under an LRU of one file per
thread; a checked body keeps only the nodes its expansions added, over the declaration copy, never a second copy.
Measured 2026-12-22 at 1M generated lines (design repo: `experiments/mini-d/`): a frontend holding each declaration
three times, in the file tree at 188 bytes per line, its position-free copy at 300 and its expansion inside the checked
body at 431, spent 920 of its 1 303 accounted bytes per line on them, 70%; one copy saves about 500 bytes per line, a
2.2 GB peak to about 1.7 GB.

- [ ] **R-381** The firewall holds only because every query keyed below the file returns position-free values: token and
      node indices, spans and diagnostic locations relative to the declaration's first token, scope problems by name,
      never an absolute offset; the per-file diagnostics query, `file_diagnostics(file)`, adds the declaration's start.
      `declaration_syntax` holds the copy and `signature_syntax` the copy with its body removed;
      `declaration_signature` reads only `signature_syntax`, which a body edit leaves equal, so salsa backdates it.
      The query-counter live invariant of the simulated session suite, Live invariants, is its test: a body edit
      executes `body_check` once and, in a session that asks for the function's hash, a test or `nya watch`,
      `function_code` once, in `nya lsp` never, and both once more for each function whose body holds the edited one,
      whose text it is part of or, for an index operator of `std` and what it calls there, whose code it is part of, and
      `declaration_signature` never, and an inserted line above a declaration executes none of its queries past
      `declaration_syntax`. P0 for the counters, week 4 for the invariant over `declaration_syntax`, P2 for every query.
      Measured 2026-12-22 (design repo: `experiments/mini-b/`): absolute token ranges in a declaration's syntax made one
      inserted line re-run 60 of 60 bodies, and only the query counters showed it. Measured again 2026-12-22 with the
      two queries (design repo: `experiments/mini-d/`): a body edit ran 0 signatures, 1 body and 1 `function_ir`; blank
      lines and a comment above every declaration ran none and left every IR hash equal; one signature part and one body
      part in a single query cannot backdate apart, since salsa compares a whole result.

Revalidation costs about 200 ns per memo the asked query reaches, so the edit path never asks a whole-program query: a
body's operators and conversions are looked up in `file_operators(file)` of `language/core` and of the scopes declaring
its operands' types, from names alone, so that a use reads the signatures of its own symbol's and owners' operators and
needs no constant that another one names, and what is attached to a type in `file_attachments(file)` of the same scopes
and, by name, in `outlined_attached` of `std/`, never in an index of the program. A body's chains fold by
`precedence_part` of the operators they name, which asks `precedence_table(program)`, which reads every file, so a
program that stays open for edits holds what each file declares of precedence as one input of high durability:
`precedence_hold` writes it between the load and the first check, and `apply_edit` writes it again only when an edited
file's `file_precedence` differs from the held one. A load of a held program takes the files that left out of it and
reads those it adds in its jobs, and the `precedence_hold` after it adds them. A body edit then visits the table's memo
and no file's, and a memo of `std` that folds a chain verifies in O(1) after a project edit. Without the hold, as in a
command that checks once, the table asks each file's query and holds the same. The scheduler asks the edited files'
declaration queries and, through its reverse index of `callees` and resolutions, the dependants of a changed summary;
`call_graph`, `tagged`, `build_loop` and the link reach every declaration and run off the edit path. The trace counter
`schedule.asked` counts the declarations the scheduler asks, so a revision's work reads from it beside the query spans.
Measured 2026-12-22 at 100k declarations: a body edit's own queries revalidate in 0.21 to 0.26 ms, a whole-program root
in 243 to 287 ms (design repo: `notes/2026-12-22-spikes/salsa.md`).

A program pays for what it uses of `std/` and `language/`, not for what they hold, and so of the binding of a shipped
library, R-403, which declares thousands of functions. `file_outline` reads a file of either in one pass over its bytes
into 40 bytes per declaration: its name, kind and place. The pass first marks each byte that brackets, quotes or ends
something, a bit each in blocks of 64, and then goes from one marked byte to the next, so it reads the head of a
declaration and passes over its body. A name the program looks up, a member or operator of a type it has or a form by
its first word is found by the hash of the whole name; the declaration found is parsed from its own bytes, its signature
read at that first use and its body checked at the first instance the program reaches. Every query below
`declaration_syntax` is the one a project's file has. A mistake in `std/` is reported where a program reads it, at its
own place, and nothing is said of a declaration no program names, but one the precedence table reads for every program
and that does not parse. That holds of an import that names no scope, of an operator's or a group's mistake in the table
and of a language item outside `language/core` too: each is reported where the program reads the declaration it stands
in, and an item where the compiler asks for it. So `scope "std"` is a list of names: a file behind it that the load
reads is read into its outline, and nothing of it is checked before a name reaches it. Each name of a scope pattern,
`const .{ math } := scope "std";`, is a declaration of the outline with the whole statement as its bytes. Whether a
struct is a shape, R-223, is asked of the attached declarations the outline lists without a value, so a literal of it
reads none of its functions. Each name found is noted beside the queries in rounds: an edit may take the last use of a
name the round noted, so where one is mistaken or not looked at yet, or the edit is of `std/`, the edit begins another
round, an input every lookup reads, whose verification has each lookup the program still makes note its name again and
runs no query above it. The answer after an edit is a fresh database's, but for one case that lasts until the next edit:
a mistaken name that a request of the editor alone reads is reported too where the request reads it before the check of
its revision has found the names of the program. No command, edit or request builds a second database to give the
answer. Every query answers with the phase of a form of a later phase that it met and does not panic, which a test holds
of each: a query that panicked leaves no memo, so each asker would run it again, and a thread that waited for it is told
that it panicked and not with what. The phase is kept as any answer is, until what the query read changes, so an edit of
one file checks no body of another again. An operator is looked up at the types of its operands, so one of `std/` is
attached to the type of one of them, which a test holds; `nya check lib/language/core.nl` reads the file it is given
whole, as a test does with every file of `std/`, and a file whose shape the pass does not know is read whole too. The
bench `check_grown_std` checks the program of the `check` bench over a `language/core` of ten times the size, so its
budget is what an unused declaration costs.

The `scope name;` first line, R-238, is part of `file_summary`, its parameters and its `requires` are declarations of
it, *Scope parameters*. A directory's scope reads the stated names of its files'
summaries, R-021, so renaming a scope is a summary change and a body edit never is.

Default arguments, R-063, belong to the declaration. Their expressions are checked once with the signature, a generic
function's once more with each instance, in the declaring scope, and lowered at each call site as an inlined argument
expression. An argument, or an earlier default, that an inlined default reads is held in a local of the caller, which
the call and the default both read; one that no default reads takes no local. The rows of a default carry the call's
byte as their trap site, R-121. A default changing is a signature change; it re-checks the callers that leave the
argument out and no others.

The call graph and the `meta.tagged` sets are queries over per-instance `callees` and per-file tag lists, *Tagged
declarations*. Nothing walks the whole reference graph on an update; Zig spends 31 of 37 ms of an update doing exactly
that.

Inferred error unions, `Result(T, _)`, R-253, are a finite lattice. `error_sets(program)` finds the strongly connected
components of the call graph, Tarjan over per-instance `callees`, and one `component_error_set(component)` query
iterates each component to its fixed point; salsa's `cycle_fn` is not used, since its fixed point is quadratic in a
component's size, measured at 4.2 s for a ring of 10 000 functions against 24 ms for the same chain without its back
edge. Every query that may cycle as an error, `constant_value`, `constant_count_value`, `constant_body`,
`declaration_signature`, `body_check`, `function_bytecode`, `declaration_lowers`, `declaration_layout`,
`shape_requirement`, `shape_constant_types`, `alias_target`, `alias_as_written`, `macro_at`, `import_prefix`,
`import_instance`, `arguments_symbol`, `expansion`, `type_parameters`, `growing_types`, `file_operators`,
`shader_diagnostics` and `shader_code`, declares `cycle_result`, salsa's immediate fallback, which becomes the
diagnostic of R-198; a cycle salsa does not handle would panic. Salsa gives the fallback to every query on a cycle,
whichever thread entered it, as long as each declares one. Each fallback reports an untracked read, so every member of
a cycle runs again in each revision and meets the cycle again. Salsa ends the members after the cycle's first query, so
an edit that comes between leaves that one alone with an answer to reuse, beside which the others would run again as
members of no cycle, and the error would be lost.

An import with arguments has their values, so whatever asks for one may stand on a circle through its arguments, its
clause or a default, R-229. The queries that no circle can pass are these, each for its reason:

- Of syntax alone, or of the file set: the parses, the outlines, the summaries, `scope_declarations`, `scope_head`,
  `takes_parameters`, `declaration_syntax`, `signature_syntax`, `enum_value_names`, `compile_time_names`,
  `file_attachments`, `outlined_attached`, `shape_functions`, `generics_held`, the precedences, `expression_fold`,
  `destructured_names`, `names_lost`, `scope_paths`, `import_scope`, `directory_scopes` and the language items.
- Of names as the files are written, which asks for no argument: `declaration_needs`, `needs_too_long`, `needs_past`,
  `cycles`, `outlined_cycles`, `file_imports`, `macro_names` and all that is asked of a template, `template`,
  `template_needs`, `template_cycles`, `template_cycle`, `template_copy` and `template_table`.
- `variant_order` asks for the signature alone that its asker has asked for before.
- Asked by the report of a file, the walk of the program or code generation, and by nothing that an import needs: the
  diagnostics of files, scopes and names, `program_scopes`, `singles_broken`, `constants_failed`, `program_read`,
  `program_instances`, `live_body`, `declaration_names`, `evaluation`, `constant_data`, `is_index_trapping`,
  `index_input` and `function_code`.

Salsa takes an answer that equals the one before as no change, and a circle breaks that in two ways. The first query of
a circle keeps the age of its fallback, and the others do not, so one that an edit takes off the circle reads nothing
that is as young as its own last answer. And one that leaves the circle may read only what stayed equal, so that its new
answer looks as old as that, and what read the fallback keeps it. So a fallback, and an answer that followed from what
`EntryTable` knew, is `Unkept::InRevision`: it equals no answer, and a query that has one before or after an edit has
changed. What read such an answer holds for no longer than it: its own answer is `Unkept::InRevision` too and reports an
untracked read, so the next revision runs it from its own asker again. A body whose clause is on a circle keeps such an
answer too, though its check reports the clause: were its readers verified, the circle would be entered at that body.
Only a program with such an error, or with evaluations that nest, pays for it.

Where a circle is met decides which of its places the errors name, and salsa verifies what read the changed file before
it runs it, so the first query of a new circle runs apart from the evaluations it would stand in. An import without an
end is found by counting scopes, and `ScopeTable` counts those that the queries of one revision make, none that a memo
answers. So a database that was asked before may give other errors there than a new one. It says when it may,
`Database::may_follow_order`: a query of this revision met a circle or an entry without an answer, or the imports that
lead back to their own file gave more than 256 scopes from within others, which each bound of R-229 needs. For that the
table holds what each import gave last, in whatever revision. The answers then come from `Loaded::unasked`, the same
texts in a database that was asked nothing, whose files are checked one after another on one thread: `nya check` does so
after a circle met on several threads, and `nya lsp` after each check that may follow the order, LSP and the tool
surface. Any other program never pays for it.

A template's own cycle is `template_cycle`'s. Name and type resolution read a declaration's kind, type, function,
constant or import, from its file's summary, never from its signature, so `const f := fn(a: f)` never asks `f`'s
signature from inside it. Every query user text reaches is acyclic by construction or declares `cycle_result`, and the
`check` fuzz target gates it: measured 2026-12-22, it found that panic in 30 s where the kind came from the signature
(design repo: `experiments/mini-a/`). The fallback marks its result cyclic, and the steps are the shortest way of names
back to it, found by `cycles` and `instance_cycle_diagnostic` over what each declaration needs and the names in the
bodies; the cycles of constants through their values have their steps from the suspended evaluations instead,
`constants_failed`, which asks for no constant that needs itself, and `constant_count_value` for a count, whose own
cycle through signatures ends in the fallback. Which query meets a cycle first depends on thread timing, so the
diagnostic is rotated to start at the step with the smallest stable key and reported once per cycle, from whichever
query found it, R-198.

The machine code cache, R-017, keys on the hash of the function's nya IR, which already contains the bodies it inlines,
plus target and compiler version. A fresh process reads `out/cache/` and skips every unchanged function. Constant
values persist the same way, keyed by `(InstanceId stable key, canonical argument encoding, input hashes)`, R-289, so
a warm build runs no unchanged compile time code; salsa itself memoizes in memory only. IR hashes, machine code,
constants, types and signatures persist; syntax trees only if the warm build misses its 1 s budget.

Each cache file is raw arrays: a header of magic, format version, compiler version, checksum and section table, in this
order, then 64-byte aligned sections of plain values and per-entry record tables. It is written to a temporary file and
renamed, mapped and cast in place with bounds-checked slices, so a corrupt file can give a wrong answer but never
undefined behaviour, and its xxh3 is checked at load, so corruption is a rebuild. The versions are compared first, and a
file of another one is rebuilt without its checksum; the checksum covers every byte after itself, the section table
among them, so a test tells the two misses apart. No serde format, no rkyv and not salsa's `persistence`. A query
finding its key in the mapped cache copies the slice out. Measured 2026-12-22 at 1M lines, 277 bytes per line on disk: a
mapped cache loads in 0.03 ms and answers its first query in 0.02 ms, 13 ms with the checksum; postcard takes 167 ms,
bincode 343 ms, salsa's `persistence` 2.8 s, 82% of it erased-serde dispatch (design repo:
`experiments/bench-io/REPORT.md` 2).

- [ ] **R-017** Generated machine code is cached under `out/cache/`, keyed per function by the hash of its nya IR, which
      reads no id value, nya IR, and holds the bodies it inlines, the target, its target features, R-232, the mode with
      its optimization level and instrumentation, R-134, and the compiler version, and a file's module is regenerated
      only when one of its functions' hashes or the set of them that the program reaches changed, so a fresh process
      skips every unchanged function. Compile time results are cached beside it: each constant's value is keyed by its
      instance's stable key, its arguments' canonical encoding, R-289, and the hashes of the inputs it read, so a fresh
      process runs no unchanged compile time code; each entry keeps the steps and bytes it charged, R-080. A file
      `file.embed` reads is hashed once at its first read in a build, and the build uses those bytes; a different hash
      at the end of the build is a warning that the result is stale.

### Scope parameters

A file with parameters on its scope line, R-229, R-238, is one scope for each set of arguments that the program's
imports give it, and the file as written is the scope with the defaults.

- The key. A `SourceFile` is either a `SourceInput`, the salsa input of a path and its text, which is the file as
  written, or a `ScopeInstance`, the interned id of 4 bytes of such an input and its arguments, each a name and a value
  in the canonical form of R-289. Both fit the 8 bytes of the input's id, and a file as written is never interned. A
  declaration's key holds its `SourceFile`, and the keys of instances, types and symbols hold the declaration, so all
  that a scope declares differs from what another scope of the file declares, and none of those keys grew. The list
  holds only the arguments that differ from what the parameter's default gives beside the others. So an import without
  arguments, one with `.{ }`, one that writes a default out and the file as written are one id, in whatever order an
  import sets the parameters.
- A parameter is a declaration, a constant of its declared type, whose copy is made from the parameter's node, so names,
  needs, counts and the tools find it as they find any constant. Its value is its default's, and in a scope that has an
  argument for it the argument, `argument_given`, in place of its body and of its evaluation. Its name follows R-210 as
  any parameter's does: one that a constant of the file, the prelude or a type of the language has is one error, at the
  parameter.
- The clause is a declaration too, of the kind `clause` and the name `requires`, a reserved word, so that no name in the
  source finds it. Its entries are constants that it holds, as those of a function's clause are, R-240. The file as
  written reports the entries that its defaults do not meet, at the entry. Under arguments the import reports them.
- The import. `import_instance(import)` finds the file under the arguments, or what is wrong with them. It matches the
  literal's names with the parameters as a struct's literal is matched with its fields, R-117. Each argument is a
  constant that the import holds, checked against its parameter's type and evaluated as any constant.
  `import_prefix(import, count)` gives the arguments of the first parameters, under which the type of the next is read,
  so `scope ring(slots: u64, first: u8[slots])` takes an array of the length the import sets. Then it checks the clause
  in the file under the arguments. The import's `declaration_signature` names the file it found, so an edit that leaves
  the arguments equal executes nothing of what names the import. `scope_head(file)` is what an import reads of the
  scope line, so an edit of the file's bodies executes nothing of the import.
- The program. `program_scopes` finds the files under arguments from the imports with arguments of the files whose
  `FilePrecedence`, which an edit holds already, says that they have some, in the order of the path and of the source:
  all that one import leads to, depth first, before the next. What reads every declaration, constant or function of the
  program reads `scopes_all`, the files and those. What reads syntax alone reads the files: the precedence table, the
  language items, the scope paths, the directories.
- The needs, R-198. What a declaration needs is read as the files are written: a name that leads through an import with
  arguments needs the import and the declaration of the file as written, and the import what its arguments name, the
  parameters it sets and the clause. An argument has a type, its parameter's, so it names what the value of a constant
  with a declared type does: a path that it is, and not what an `if` in it would read, which its evaluation finds. No
  argument is evaluated for it, so a circle through arguments is found before
  anything runs in it, by the same walk and with the same N0041 as any other. Where a circle comes back to a scope under
  arguments that are computed from its own parameters, the error is N0050 at the import that computes them.
- The end. A program writes as many sets of arguments as it likes, and what follows from itself has to end, R-229. An
  import repeats where it stands in a scope that it made itself, itself or through others. What repeats counts for the
  import of a file as written that the way to it began at, for each file apart: several imports that each change another
  parameter share one count, where one for each would let them multiply. After 256 scopes of one file that way has no
  end. Every import that stands on it more than once is dropped with the scopes it led to, and the one of them with the
  smallest stable key has the N0050, which names the bound that was met: 256 of one scope, 256 steps through several, or
  the 65,536 below. The search goes on with the imports that are left, so another growth is an error
  too, and ends for good once those have repeated 256 scopes for each file of the program. A scope counts for the import
  that leads to it first and is not followed again. An import that so led to a scope of one before it has a walk of its
  own afterwards, `walk_alone`, once some file has more than 256 sets of arguments, so whether it has an end does not
  follow from what stands above it.
- The scopes in any order. A query that follows an import may come before `program_scopes` or within it, so a table of
  the revision, `ScopeTable`, counts all that any query makes, before the clause is checked, since that may lead to the
  next scope. The first written import that repeats more than 256 scopes of a file there is the long one, and is refused
  after 512. From the moment it is long, all other imports together may repeat 512 scopes for each file of the program,
  also where the long one ends before it is refused, and then no import in a scope under arguments gives one. So the
  long import and all after it make at most 4 x 256 scopes that repeat for each file of the program, in whatever order
  the queries come. A scope under the first arguments alone, which a type or a default is read in, counts apart for each
  such parameter: the long import may repeat 512 of a file for each of them too. The check of an argument that is there
  already may make one more for its type, after the end too. What imports made before any was long is bounded by the
  program alone, 256 scopes of a file for each written import, as in a program that is legal: four files in a ring that
  ends after 1000 scopes have 4000, a ring of them for each file.
- The scopes that no written import gives. The type or the default of a parameter is read under the arguments known by
  then, and what that scope leads to counts for it and not for the written import. So where each step of an import reads
  such a type, a legal import of `n` steps makes about half of `n * n` scopes: 561 for 31 steps, 31,878 for 250. All of
  them together end at 256 x 256 = 65,536, with N0050: twenty imports of 22 steps are legal, and twenty of 250, which
  would make 637,000, are refused though each alone is not. A way on which one import repeats more than 256 times is
  long too, and so is, once there are 1024 such scopes, one of more than 256 steps through any files.
- The order. A check therefore asks `program_scopes` before all else, on one thread, Checking on all threads, and that
  follows one import to its end before the next. An import that ends so gives no scope, reports an untracked read, and
  has a check on several threads begin again on one, so that the answer is the same on each count of them. Where the
  table ends one before the walk met a bound, the walk ends too, `walk_end`, and of the imports that lead to each other
  there the one with the smallest stable key has the error.
- The depth. Scopes whose arguments need each other are evaluated off the stack, as entries and counts are: where more
  than 8 evaluations stand in each other, `body_foresee` reads `import_instance`, `import_prefix`, `alias_target`,
  `macro_at` and `expansion` apart from their queries, notes each argument that is not known yet and evaluates it first,
  `EntryEvaluator`. So the count of scopes is the only bound.
- Syntax is shared. The copies, the folded chains and the summary of a file under arguments are those of the file as
  written with the ids of its own declarations, and no text is parsed twice.
- The report. The check of a file runs the steps of its scopes under arguments after its own. A mistake that stands in
  the file as written too is one error, R-142, and one that only the arguments bring has a note that names them, ``in
  `ring(slots = 1024)` ``.
- `@single`, R-229, is checked in the file of the later import: the imports are read depth first from the root file in
  the order of their lines, and the first that names the scope under other arguments than an earlier one is the error.
  An import of a directory gives the scope as written only where a name leads through the directory into the file.
- What a whole file is asked for, the templates and macros it sees and the scopes whose attachments it reads, takes an
  import with arguments as the file as written and finds the scope under the arguments where a use takes a name from it.
  So an argument may use a template of the file that holds the import, and no table waits for the value of an argument.
  Such an import, and a scope pattern over one, is `"lib/ring"()` in the summary, which marks that its arguments are
  read lazily.
- The tools answer in the file as written: a name found through an import with arguments is the declaration that the
  text holds, so its uses, its rename and its definition take in every scope of the file, and its type is that of the
  scope the import gives. A rename of a parameter changes the names in the literals of the imports too.
- The symbols. The scope path of a file under arguments is the file's with the arguments, `lib.ring(slots = 1024)`,
  R-025: a number, an enum's value and a string of at most 64 bytes as text, any other value as `#` and the hash of its
  encoding. Its functions lower to a module of their own, whose name ends in the hash of that list.
- A parameter without a default has a type and no value in the file as written. All else of the file is checked, R-197,
  and what needs the value says nothing and is checked under the arguments that an import gives. An import that leaves
  such a parameter unset is an error at the import, and a name that leads into the file through a directory's scope is
  one at the name. The functions of such a file lower under arguments alone, and as the root of a build it is an error.

A program without parameters pays one empty list beside its file set, in one field of `Program`: the files whose scope
line takes parameters or whose imports set some. The job that loads a file tells what that file does, so the load asks
nothing for the list and writes it only in a program that uses parameters. An edit writes it where a file it changed
does other than before, and the tokens of a file added outside a load tell what that one does. All else asks the list
first. What reads the file set has it with it, and what asks for one file asks `takes_parameters`, whose answer stays
the same when a file is added or gone. So no other query of this section runs. What is left is the look at which of its
two kinds a `SourceFile` is, and the queries' own tables, once for each database: measured on 2026-12-30, 0.9% more
instructions in `check_program`, 0.1% in `nya check` of `examples/hello`, and no difference in time. A body edit in a
file with parameters parses it once and checks the edited body once for each scope of the file.

A file of `std/` or of a binding is read declaration by declaration, and its outline holds no scope line yet, so an
import that sets the parameters of one waits for P5, as does one in such a file.

### Salsa, with a fence around it

Salsa gives the build and the language server one database, cancellation, durability, LRU and fixed-point cycles, R-003
and R-081. Rewriting that is months of work that buys nothing the spec asks for.

- [ ] **R-003** The compiler is a salsa database. Source files are inputs, parsing and checking are tracked queries, and
      the language server and the batch commands share the same queries. The type pool and every interned kind that
      compile time memory can hold are immortal for the session, their count and bytes reported at a session's end as
      the counters `intern.names`, `intern.bytes`, `intern.types` and `intern.type_bytes`, which the memory budget table
      is read from: every salsa-interned kind is declared `revisions = usize::MAX`, since salsa's default of 3 collects
      and reuses slots. No query result is LRU-bounded on the hot path; LRU eviction applies only to derived data that
      holds no handles and whose readers re-execute only after it changed, `file_parse` the one such query, Incremental
      model and queries.

Determinism. Salsa results are pure functions of inputs. Its nondeterminism is in id allocation order and in which
thread computes a shared query first. The id rule removes the first. The second changes timing only, never results,
because queries are pure, which compile time purity, R-078, guarantees.

Speed. Queries are never made per expression or per token. Measured 2026-12-22 (design repo:
`notes/2026-12-22-spikes/salsa.md`, `experiments/bench-pipeline/REPORT.md` 3): salsa costs 0.3 to 0.8 us per executed
query cold and 50 to 300 ns per memo hit, 100 ns per fresh intern; a million lines are 50k to 100k declarations, so 400k
to 800k memos. The pair grain executes 3.7 queries per declaration, 1.66 of them `declaration_syntax` and
`declaration_signature`, at 0.57 to 0.73 us each, 27% of a 10 us check's CPU; a body edit's edit path takes 0.19 ms at
100k declarations. Nested queries cost about 1 KB of stack per level.

What it blocks. Salsa's internal wait on a query another thread computes uses its own locks, invisible to a simulated
scheduler unless salsa's `shuttle` feature routes them, Deterministic simulation. So the simulation explores job orders
on one OS thread, and real interleavings are tested by comparing output hashes across thread counts. Salsa never spawns
threads itself: its default `rayon` feature is off in `Cargo.toml`, so `salsa::par_map` does not exist. The writer
waits until every database clone is dropped, idle ones too, so a worker drops its clone before its run returns or when
it unwinds, and a query that runs long polls `unwind_if_revision_cancelled` every 4096 steps; measured, the writer then
waits 34 to 71 us.

`Program` is a `#[salsa::input(singleton)]`, so a tracked function takes `&dyn salsa::Database`, the literal type salsa
0.29 accepts, and the one-argument queries read as this spec writes them. `Database::apply_edit(paths, texts)` is the
one way a source text is written, for the driver, the language server and hot reload alike, while `program_set` writes
the file set and `embeds_apply` the embedded files; it returns the changed declarations, so `crates/lsp` and
`crates/cli` need no salsa dependency.

Salsa 0.29 stays, at declaration and instance grain, behind the project's own scheduler, with an exit criterion measured
in the speed phase. Revalidation after a body edit is budgeted under 3 ms at one million lines over the edit path's
query set, a gate from P4 under Speed and memory budgets. If it exceeds 5 ms there, or salsa bookkeeping exceeds 15% of
check time, the memo layer changes in this order: first `body_check` fuses into `function_code` for `nya build`, then
the memo layer is replaced by a Zig-style analysis-unit table behind the same query functions; between 3 and 5 ms the
gate fails and a dated decision either raises it or orders the change. The 15% is measured at P4 on the real checker,
since the pair grain misses it on modeled 10 us checks and only a fused grain meets it at its edge: the trace counter
`salsa.bookkeeping_ns` sums the nanoseconds salsa spends outside query bodies, memo lookups, revalidation and
dependency edges, and the share is it over the `check` span. Writing every phase
as a query from the first commit keeps that change local.

Churn. salsa breaks its API in most minor releases, 0.29.0 among them. It is pinned as `salsa = { version = "=0.29.0",
default-features = false, features = ["macros", "inventory", "salsa_unstable"] }`, `salsa_unstable` for the
`memory_usage` the memory budget table reads. Queries are declared in one module, `crates/frontend/src/database.rs`, as
thin `#[salsa::tracked]` wrappers over plain functions; the rest of the compiler calls plain functions over them, and a
CI check from P2 finds salsa's macros nowhere else, so an upgrade is one module plus its macros. It is upgraded only at
a phase boundary, gated by P2's LSP session simulation and P4's byte-identical 1-vs-8-thread build. The queries are pure
functions of their inputs, so a hand-written memo table behind the same module is the written fallback should salsa
stall.

## Parallelism

`crates/harness/src/jobs.rs` owns every thread. Its `Executor` trait has two implementations: `ThreadExecutor`, a
work-stealing pool over `crossbeam-deque`, and `SimulatedExecutor`, one OS thread with a seeded ready queue. Each worker
of a run holds one database clone, salsa's handle for a reader: salsa's database is `Send` and not `Sync`, so no
`&Database` crosses a thread, and the calling thread clones it once per worker, the step a prototype that checked its
files serially lacked (design repo: `experiments/mini-d/`). Worker threads run with 64 MB stacks, since a 10 000-deep
query chain overflows 8 MB, and so does the process's main work, which `deep_stack_run` starts on a thread of its own.
Every phase calls `batch_run` on one persistent pool. It gives each worker a cursor over ranges of indexes, 16 bodies or
functions at a time and one file or constant, unless a measurement says otherwise, so a run allocates for each worker
and never for an item. A worker builds its state in its own scratch, The memory system, and drops it and its clone
before the run returns. Results are stored by index, never in completion order, so a phase's output order is its input
order whatever thread ran it, and objects are sorted by module name before the link. A run of few items wakes nobody and
runs on the caller. A counter that several threads write has a cache line of its own. The `Executor` also runs a
long-lived task, the build loop's, and two priorities, the language server's open files first. A long-lived task is
resumable: the build loop suspends at each `next` with its frames in the interpreter's arena, so `SimulatedExecutor`
steps it as one more job in its seeded queue and the real executor gives it its own thread. Measured 2026-12-22 (design
repo: `experiments/mini-a/`): 3.6 times on parse, 4.9 on check and 7.2 on codegen at 8 threads, and byte-identical
executables over 1, 2 and 8 threads and four simulated orders on the first run.

| phase               | work                                 | waits on                         |
| :------------------ | :----------------------------------- | :------------------------------- |
| parse and summarize | one per file                         | nothing                          |
| signatures, layouts | with the bodies, one per declaration | the summaries it reads           |
| bodies              | one per declaration                  | the signatures it calls, through salsa |
| instances           | one per instance of a wave, sorted   | the wave before, the first the bodies |
| constants           | one per constant of a level          | the level before                 |
| outlined names      | one per name a round found           | the round before                 |
| the walk            | none, one thread over the answers    | every answer above               |
| reports             | one per file                         | the walk                         |
| reached functions   | none, one thread over the callees, in a build | the reports             |
| lowering            | one per instance                     | the reached functions            |
| C signatures        | one, after one per file module that describes its own | every module to generate, R-303 |
| codegen             | one per file module, at most 100 functions each | its functions' IR, the C signatures |
| tagged sets, checks | one per check and per tag, consuming the canonical stream | every declaration, R-015 |
| build loop          | one dedicated thread                 | the messages it consumes, R-260  |
| link                | one                                  | every function the program reaches |

Ten kinds of step wait on the whole program, R-015. Six are a constant whose value reads `meta.tagged`, the `@check`
functions of R-246, the build loop's `.checked`, R-260, clang's classification of the C signatures, R-303, what the
modules of a build share, R-069, and the link. Four are the checks': after the bodies, after each wave of instances,
after each level of constants and after each round of the names of outlined files. Then one thread walks the finished
answers and the files report, before a build lowers anything, Checking on all threads. In a build the walk that marks
what the program reaches, One lowering in a build, follows the reports. It is no further wait, since every check is
finished by then. The signatures are no fifth, since salsa orders a signature before the bodies that read it; one is
added only if the measurement after the refactor's second wave shows threads waiting there. The classification waits
until each module to generate has described its signatures, and code generation waits for it, since clang is opened once
for all of them; nothing else happens in that wait. What the modules share, Backends, linking and targets, is read from
the program's nya IR before the first module is written, for `std`'s small instances in every mode and for all functions
in `release` until the units join at P10. Its walks run in parallel and only the merge of their results is serial.
Measured 2026-12-23 on 1M generated lines, 43 208 functions in 722 modules, on a loaded machine: in `debug` 30 ms on one
thread and 19 ms on 32, in `release` 61 and 20 ms, the serial merge 0.1 and 0.8 ms of it. The compiler's own handlers,
tag checks and `@check` functions, consume the canonical message stream in parallel, and their diagnostics merge by the
reorder key; the build's loop runs on its own thread. A constant's type may depend on its evaluation, so evaluation is
ordered by dependency rather than run in one pass, and independent constants run in parallel.

- [ ] **R-015** Files parse in parallel, function bodies check in parallel, and functions generate code in parallel. The
      whole-program waits are only those that Parallelism, under Compiler architecture, lists. Bodies checked and
      lowered on all threads, P2's before, and constants evaluated in parallel in dependency order, P3's before, moved
      on 2026-12-25 to the refactor of R-378, before P0's exit. The compiler's own handlers consume the message stream
      in parallel from P5.

Each stage is parallel from the phase it lands in, never added later: files parse and functions generate code in
parallel from P1a, bodies check in parallel with the refactor of R-378, Plan. A stage that lands on one thread is a
defect, not a later phase's work. A worker's range of bodies keeps its arrays in one core's cache. Measured 2026-12-22,
parallel file jobs add 0.3% instructions at 8 threads (design repo: `experiments/bench-pipeline/REPORT.md` 1); wall-time
scaling past 4 threads was not measured on an idle machine. The output is byte-identical across thread counts: functions
are laid out by symbol, data deduplicated by content hash, and the build timestamp comes from `SOURCE_DATE_EPOCH`,
R-079.

### Checking on all threads

A check runs in these steps, and its output, diagnostics and their order are those of one thread, byte for byte:

1. Ahead. In a program whose imports set parameters one thread first finds the scopes under arguments, `program_scopes`,
   and where they have no end step 8 follows at once. One run over the declarations asks scope diagnostics, signature,
   clauses and body. Then the instances run in waves, each wave those the one before found, sorted; then the constants
   by level; then the rounds of the names used of outlined files. The waves end at the depth of 64, or once one is over
   more than 16 lists of arguments and four for each list of the first wave: where instances multiply, each wave holds
   twice those before it or more, and the walk alone tells whether they end.
2. The answers only fill salsa. Nothing is reported, and no form of a later phase is noted.
3. The walk. Every worker's clone is dropped, and one thread calls `outlined_reads_find`, which asks the program and the
   names used of outlined files in their order and finds the answers ready. It runs before the first file is printed.
4. The depth. If the walk passed over a form of a later phase, which an instance beyond the limit of 64 is until P5,
   `names_round_begin` starts a new round and the walk runs again without the first step, so that the names noted are
   only those the walk reads.
5. The reports. `file_check` runs once per file, in ranges, with folding, shader rules, duplicates and directories
   inside it. Each returns its diagnostics and the first form of a later phase it met; the caller takes the forms in
   load order, within a file in the order of the steps, and prints in file order.
6. A crash. If a worker crashes ahead, the caller begins a revision, and the walk meets the crash at its place. If the
   walk or a report crashes, the reports of the files before are printed, a revision begins, and the rest is reported
   one file after the other.
7. A second evaluation above 64 MiB while one runs ahead, in a report or in the lowering is given up, treated as the
   crash of the step before, and evaluated on one thread, The memory system: a constant given up by its level before the
   walk, one of a body by the walk or the report, one of a report as the rest is reported one file after the other. The
   lowering starts over on one thread.
8. A circle. Which errors declarations that need one another give follows from where the circle is met first, and that
   from what is known by then, R-198. So a query that meets one ahead or in a report beside others is given up, and
   salsa keeps no answer of it. The program then gets a second database with the inputs of the first,
   `Loaded::unasked`, which reads no file again, and one thread checks every file in it, in order, and writes from the
   first file on that no report was written for.

Running ahead changes speed alone: an answer the walk never asks for is reported nowhere.

The project-owned `Executor` with `crossbeam-deque` is used, not rayon. Rayon's global pool cannot be swapped for a
seeded one, and the simulation needs every spawn to go through one trait.

## The compile time interpreter

The interpreter runs a register bytecode compiled from the checked bodies, `CheckedBody`, the structure `meta.body`
reads, R-244. It needs no IR first: compiling a body costs about 0.2 us, so compile time code runs as soon as a body
checks. The bytecode is compiled from `CheckedBody`, never from nya IR, so it shares no lowering with the backends and
stays the independent oracle of R-349 and of the `macro_native` target. It lays memory out with `type_layout` and the
target's sizes, R-080, so `size_of` and struct offsets agree with the executable, and it expands `defer` and default
arguments by the rules the lowering uses; the differential tests under Fuzzing hold it to the backends' output. A
`tail` call, R-390, is its own opcode that overwrites the current register window with the arguments and jumps, so the
interpreter's frame stack never grows on a tail cycle. Its counter `interpret.frames_peak` is the deepest that frame
stack grew in one run, in frames; since the frames live in the arena and the dispatch never recurses, a tail cycle "on
a 64 KiB thread stack in the interpreter" is a cycle whose `interpret.frames_peak` is the same for 10 calls as for 10^8.
Checking and evaluation interleave: a constant's type can depend on a call, and that call is checked first.

- [ ] **R-349** The interpreter has a reference mode, Miri's design over the same bytecode: budgets kept, memo caches,
      suspension shortcuts and speed paths off, and on the checks the release backend lacks: provenance on every access,
      per-byte initialization, validity at every typed load, R-087's ranges, and for threaded code R-297's
      happens-before state and R-202's store histories over R-314's scheduler, so it traps on every entry of the
      language's closed list of illegal behaviour, R-325, that an execution can show, on every host and for wasm and
      `none` code, where ASan does not run. It is the judge of P10's differential: a generated program it finds illegal
      is discarded, as Csmith's must be, and any other disagreement between executors is a compiler bug. `nya test
      reference` runs a test suite under it, slowly, as `cargo miri test` does; CI runs `std`'s suite so within 100
      times `test`'s time. The written core semantics is tested by this mode, never proved. P3: it traps on every
      illegal behaviour fixture.

The interpreter keeps its state on the heap, not on the Rust stack: its frames, their register windows and each frame's
instruction cursor live in the interpreter's arena beside the allocations of Compile time memory, below, and the
dispatch is a loop over that frame stack, never a recursive Rust call. So a suspension is the arena as it stands, and a
checkpoint of the message loop copies the arena and resumes from it, R-260. Measured 2026-12-22: a heap-frame tree walk
costs 2.0 to 2.4 times a recursive walk and 3 to 6 times the bytecode, which suspends the same way; interpreting nya IR
is 1.8 to 2.4 times slower than the bytecode and would share the lowering it should check, so compile time code
never runs on nya IR (design repo: `experiments/bench-pipeline/REPORT.md` 2).

Compile time code is pure, R-078. It reads source and the files `file.embed` names, R-105, and those become inputs of
the query that read them, so a baked table rebuilds when its file changes and the editor computes what the build
computes, R-081. An `.nc` or `.ns` file among them is bytes to the compiler: `std/serde` reads it in the interpreter,
R-411, so the compiler holds no evaluator and no schema of either; its parser reads them for `nya format`, the
tree-sitter differential and the editor alone. Anything with an effect, writing a file or running a tool, is a request
on the `Builder` that `nya build` carries out after `main` returns, in order: the same shape as run time I/O, R-139,
requests as data carried out at the edge. Reaching a `@c_import`, a GPU builtin, a pointer made from an integer or a
platform module is the error of R-077 at the compile time call.

### Native macros

A user macro compiles once to native code, `macro_code(definition, target)`, cached under `out/cache/macros/`, R-345. It
lowers through nya IR and LLVM's ORC inside the compiler's process. `crates/frontend` cannot depend on `crates/backend`,
so the driver injects a `MacroCompiler` trait into the database and the frontend calls through it. The prelude's macros
ship compiled with the toolchain, one entry per host and target, read in place beside `lib/` and never copied into a
project's `out/`. Until ORC runs in the compiler, Plan, macros run in the interpreter, which stays the reference: the
`macro_native` fuzz target holds native output equal to it. Native code is laid out with the target's sizes, not the
host's: every target is little-endian, R-012, floating point is fixed, R-042, and every type whose layout differs
between targets, one that holds a pointer or a C type among them, is lowered with the target's layout. A macro for a
target whose pointers are not the host's size runs in the interpreter, since native code dereferences the host's
addresses, so R-080 holds for native macros too. A vendored package's macros run in the interpreter unless the root
grants them native code, R-274.

- [ ] **R-345** A macro's native code, R-274, compiles through nya IR and ORC in the compiler's process, R-069,
      cached by the nya IR hash of everything it can reach, as R-017 keys inlined bodies, plus the host, the target and
      the compiler version, `macro_code(definition, target)`, since its code may read `build.target`, so a helper edit
      is a new key and a later build and the language server call the compiled code. The same native path runs any
      compile time function whose interpreted steps pass the tier-up threshold, keyed the same way, the interpreter
      staying the reference. Native compile
      time code is compiled with trap checks and a step counter on every loop back edge and call, counted exactly as
      the interpreter counts, and runs on a guarded thread, inside the macro host process of R-081 under `nya lsp`,
      whose trap handler turns a trap or a budget overrun into the compile time error with its call stack, R-080.
      Tiered-up code charges the evaluation's one step counter, which it reaches through a pointer argument, so the
      steps before, during and after a tier-up sum to what the interpreter alone would count; at zero, and every 4096
      steps, it calls the host, which raises the budget error or unwinds a cancelled revision, R-081, so an endless
      loop in tiered code stops as one in the interpreter does. A call from tiered code to a function not yet tiered up
      runs it in the interpreter through the host. The interpreter's frames and allocations are host memory and its
      addresses host pointers, Compile time memory, so tiered-up code takes aggregates by address and writes results
      through a destination as compiled code does, and a function returning `?T` or a `Result` tiers up like a scalar
      one. A fault the handler cannot classify reruns that call in the interpreter, after a restart of the macro host
      under `nya lsp`, never of the server, and reports the native fault as a compiler bug. Where native and interpreted
      results differ, the interpreter's is used, the difference goes through the crash funnel as a compiler bug, and the
      native entry is evicted. Every expansion of a macro is an interned salsa entry, R-003, keyed by the input's hash
      and the macro's code key, so an edit of the macro or of a helper it reaches expands its uses again, and any other
      edit expands again only its own uses. The interpreter opens the trace span `interpret.tier_up` where a function
      passes the tier-up threshold, once per function tiered up, its argument the ORC optimization level, 0 for `-O0`,
      and counts each call entered in tiered-up code in the trace counter `interpret.native_calls`.

### nya IR

`IrFunction` is a typed SSA CFG with block arguments. Its parts are `blocks`, `instructions`, each an opcode `u16`, a
type word `u32` and two `u32` operands, `extra`, a list of `u32`, `layouts`, the function's own table of aggregate
layouts, `cleanup_scopes`, each scope's parent, and `sites`, the source site of each instruction that can trap, beside
its symbol, its result type and the C symbol it may have. An instruction's type is a machine class, `b1`, `b8`, `u8` to
`u128`, `s8` to `s128`, `f16`, `f32`, `f64`, `ptr` or a vector of one but `ptr`, or an index into `layouts` for an
aggregate, never a `TypeId`. A layout also says what C alone reads beside its bytes, R-303: whether it is a C union, and
the alignment a field was given by itself. An array is a layout of one field repeated to its size. A function C calls,
R-058, carries the C symbol it is called by. A function holds the size of a `ptr`, its target's, R-012, which the
verifier holds equal across a module and which the hash and the dump say where it is not 8. `f16` is only moved and
converted, R-199: no arithmetic and no compare takes it. A row over vectors traps when any lane does, before any lane's
result is used. A compare's predicate is part of the opcode, and a conversion's source type, signedness included, is its
operand's machine class, since two operand words leave no room for either. nya IR's hash, the R-017 key, never reads an
id value: a `call`'s `InstanceId` hashes as its stable symbol plus canonical arguments and a layout as its canonical
type key, the keys of Interned ids and arenas, so one function's IR hashes equal in every process. Interned ids are
first come, first served, so a hash over them would miss the disk cache across processes and could let two different IRs
hash equal and serve wrong code. A test builds one program in two processes at different thread counts and asserts equal
IR hashes per function, from P3. An instruction is 16 bytes; variadic operands live in `extra`, never an enum with heap
payloads or a box per instruction. Measured 2026-12-22 at 1M instructions: struct-of-arrays holds 17% less at the same
speed on passes reading every field; a 32-byte Rust enum with a `Vec` per call costs 1.9 times the memory and 12 times
the cycles to scan opcodes; a box per instruction 3 times the memory and 2 times the build (design repo:
`experiments/bench-data/REPORT.md` 5). Every layout is resolved, every conversion explicit, every `defer` expanded into
cleanup edges, every overload and operator resolved to one `InstanceId`, every default argument inlined at its call. It
is the one input of LLVM and SPIR-V, and its hash is the R-017 cache key. The interpreter does not read it, and the cost
is one more place that expands cleanup edges, which the differential tests cover. `crates/frontend/src/interpret.rs`
compiles and runs the bytecode; its target is about a hundredth of debug executable speed, a target measured at P3 by
`benches/compile_time_execution`, and the step and memory budgets are the real guard. The speed question is settled at
P3 on real work, not at P11: `benches/compile_time_execution` runs a compile time corpus taken from nyangine, its books
read by a reader the bench writes, since `std/serde` is P8's, its SoA tables, its tag sets and one shader, with a budget
per item. Memory stays bytes plus masks, never a value per element, which is what made Zig's arrays slow. A function
tiers up to ORC `-O0`, R-345, once its interpreted steps pass about 1 ms of work, twice the measured break-even; `-O1`
for compile time code waits for a measured need. Measured 2026-12-22 on four kernels and `fib(15)`: the bytecode runs at
3 to 5 ns per operation, 8 to 23 times slower than ORC `-O0`; ORC `-O0` costs 0.25 to 0.45 ms of setup per function, so
it wins after 100k to 160k interpreted operations; `-O1` costs 6 times that setup for 2 to 6 times the speed (design
repo: `experiments/bench-pipeline/REPORT.md` 2). Measured again 2026-12-22 on a register bytecode with heap frames, over
a Collatz kernel of 1.15 G steps (design repo: `experiments/mini-d/`): the interpreter took 2.32 s, 497 M steps/s, and
244 to 309 M steps/s on generated programs; tier-up at 1 000, 100 000 or 1 000 000 steps took 0.25 s, 9.3 times faster,
its compile 1.27 ms, 1.11 ms of it LLVM; native `-O0` 0.18 s and `-O2` 0.04 s. A salsa lookup of the callee's bytecode
per call cost 16% of interpreter time, so the interpreter caches each callee's bytecode per instance.

In a build the functions lie in `ProgramIr`: those of a range side by side in 12 columns of their worker's segment, each
function a range in every column, read through `FunctionRef`. Segments are joined by index and no function is copied. A
symbol is a number, given program-wide over the sorted names, One lowering in a build.

A `defer` begins a cleanup scope, R-056. Each block names the scope it lies in, and each scope the one around it. An
edge keeps its block's scope, enters one begun in it, or is a cleanup edge: it leaves the scope for a block marked as
that scope's deferred code, one expansion per exit, which lies in the scope around it. A function's expansions lower to
at most `layout::DEFER_ROWS_MAX` rows together, 2^18, since nested ones multiply by their exits at each level: past it
the lowering leaves out the expansions that follow and the function is `N0051` at its name, from `nya check` on. A
`return` and a `tail_call` stand in no scope, and a `trap` runs no `defer`. The verifier checks this by the edges
alone, so a dropped cleanup edge is an edge that leaves a scope for a block that is not its deferred code.

Each opcode has one meaning, written once, here; lowering and the LLVM and SPIR-V emitters are checked against this
table, not against each other. A scalar row's opcode, arithmetic, bitwise, comparison or float, and the intrinsic it
gives its name, R-247, is named by one rule with LANGUAGE_SPEC's precedence groups, R-269: full words, never an
abbreviation; an operation alone in its precedence group carries the group's name, `bit_and`, `bit_or` and `bit_xor`;
and a variant puts its qualifier last, `add_wrap`, `shift_left`, `compare_less`. `equal` and `not_equal` share the group
`equal`, the four orders the group `compare`; `bit_` and `float_` open the names of their families, `float_add`
untrapped beside the checked `add`; `and`, `or` and `not` are the logical operators alone, R-101. A trap is the
`meta.TrapKind` raised, R-121; "removable" marks a check `checks = .off` removes, R-121's table.

| opcode                                  | operands                          | meaning                                                   | traps |
| :-------------------------------------- | :-------------------------------- | :-------------------------------------------------------- | :---- |
| `const`                                 | a type, bytes and relocations     | a constant value of the type's layout                     | none |
| `add`, `subtract`, `multiply`           | two integers or vectors of one type | the exact result, per lane                              | `overflow` |
| `add_wrap`, `subtract_wrap`, `multiply_wrap` | two integers or vectors of one type | the result modulo 2 to the width, per lane              | none |
| `add_overflow`, `subtract_overflow`, `multiply_overflow` | two integers of one type | the wrapped result and a `b1`, true when the exact result does not fit | none |
| `divide`, `remainder`                   | two integers or vectors of one type | truncating quotient and its remainder, per lane         | `division` on zero, `overflow` on the minimum over -1 |
| `divide_wrap`, `remainder_wrap`         | two integers or vectors of one type | the same; over zero and the minimum over -1 the first operand and 0, per lane, R-095 | none |
| `shift_left`, `shift_right`             | an integer or vector and a count, or a vector of counts | bits shifted out are discarded; `shift_right` is arithmetic on signed types, per lane | `shift` on a count at or past the width |
| `bit_and`, `bit_or`, `bit_xor`, `bit_not` | integers, `b1` or vectors         | bitwise                                                   | none |
| `equal`, `not_equal`, `compare_less`, `compare_less_equal`, `compare_greater`, `compare_greater_equal` | two values of one type | `b1`, per lane for vectors; floats compare as IEEE 754, NaN unordered | none |
| `reduce_and`, `reduce_or`               | a `b1` vector                     | `b1`: every lane true, any lane true                      | none |
| `float_add`, `float_subtract`, `float_multiply`, `float_divide`, `float_multiply_add` | `f32`, `f64` or vectors of one type | IEEE 754, round to nearest even, subnormals kept; `float_multiply_add` always fused, never by a libm | none |
| `float_negate`                          | an `f32`, `f64` or vector of one  | the sign bit flipped, NaN included, per lane              | none |
| `convert`                               | a value and a target type         | exact: widening, or narrowing, float to integer and integer to float whose value the target holds | `overflow` when it does not |
| `convert_wrap`                          | an integer and an integer type no wider | the low bits                                         | none |
| `convert_round`                         | a value and a float type, or a float and an integer type | to nearest, ties to even           | `overflow` on NaN, an infinity or a value past an integer target |
| `convert_truncate`                      | a float and an integer type       | toward zero                                               | `overflow` on NaN, an infinity or a value past the target |
| `convert_saturate`                      | a float or integer and an integer type | clamped to the target's range, NaN to zero           | none |
| `bitcast`                               | a value and a type of equal size  | the same bits                                             | none |
| `local`                                 | a layout                          | a stack slot, its own provenance, uninitialized           | `stack` at function entry |
| `context`                               | nothing                           | the function's own context pointer, the hidden first parameter of R-315 | none |
| `field`, `element`                      | a place and an index              | the place of a field or element, same provenance          | none: a step is address arithmetic, and a load or store outside the provenance is illegal behaviour, R-325, R-327 |
| `load`                                  | a type, a layout included, and a place | the bytes read, an aggregate's a value no later write to the place reaches; a `validated` load checks the valid patterns of R-329: `b8`, enum, tag, `char` and a declared niche | `tag`; `uninitialized`, removable |
| `store`, `copy`                         | a place and a value, or two places and a size | bytes written                                 | none |
| `atomic_load`, `atomic_store`, `atomic_rmw`, `compare_exchange`, `compare_exchange_weak`, `fence` | a place, values, orderings | R-297's model over an integer or a `ptr`; `atomic_rmw` exchanges, adds, subtracts or takes `bit_and`, `bit_or`, `bit_xor` and gives the value held, a `ptr` only exchanging; `compare_exchange` takes a failure ordering and gives the value held and a `b1`; an atomic wider than the target's widest without a lock is an error, never a library call | none |
| `check`                                 | a trap kind, a `b1`, a message    | traps when false; never an assumption, R-348              | its kind; `assert`, `predicate`, `alias`, `uninitialized`, `limit` removable |
| `trap`                                  | a trap kind, a message            | ends the thread's run at the crash handler, R-242         | its kind |
| `call`                                  | an `InstanceId`, arguments        | a direct call; under `nya run` and `nya watch` from P4, R-002, through its slot of R-019 | `stack` |
| `call_value`                            | a `ptr` to a nya function, a `ptr` to its environment, arguments | a call through a function value, by nya's convention: the context first, R-315, the environment beside the arguments, R-053, in LLVM's `nest` register, or on `wasm64` in the thread-local word `__nya_environment`, which a closure's code reads as the very first thing it does, before any call and before any argument's copy that could call; marked `notail` | `stack` |
| `tail_call`                             | an `InstanceId`, arguments        | a call that replaces the frame and gives the function its result, R-390, a terminator; LLVM `musttail` then `ret` | none |
| `call_c`, `call_c_variadic`             | a `c_fn` value, arguments, of a variadic function how many are its own parameters | a call by the C ABI of R-303, a variadic function's other arguments already promoted | none |
| `yield`                                 | a source site number              | a schedule point of R-314, R-350                          | none |
| `asm`                                   | the block of R-241                | what the block declares                                   | none |
| `jump`, `branch`, `switch`, `return`    | blocks and their arguments, scalars and pointers | control transfer; a `cleanup` edge runs `defer` code      | none |

- [ ] **R-347** nya IR has the opcode table above, one row per opcode with its operands, meaning and traps, and
      `crates/backend/src/ir/opcode.rs` declares no opcode the table lacks. An IR verifier checks types, dominance,
      block arguments and that every exit of a scope holding a `defer` has its cleanup edge, and runs after every
      lowering in the compiler's debug and fuzz builds, as LLVM's and Cranelift's verifiers do. In an asking instance,
      R-240, it refuses a `check`, a `trap`, a `validated` load, `add`, `subtract` and `multiply`, and a `divide`,
      `remainder`, `shift_left`, `shift_right` or conversion that can trap and that no branch on its own test
      dominates; of what the traps column names, beside those only `stack` and an unvalidated `load` remain. P3: the
      verifier runs inside the `interpret` and generator targets, and a planted lowering bug, a dropped cleanup edge, is
      caught by the verifier before the differential runs. An IR interpreter is written only if P3's differential
      failures prove hard to place between lowering and LLVM; the 2026-12-18 decision stands until then. There is no
      translation validation.
- [ ] **R-350** Lowering emits R-314's instrumented yield points as `yield` at source sites, one per source load, store
      and call R-314 instruments, numbered by site before any optimization, and LLVM sees each as an opaque call it can
      neither remove nor duplicate, so the `debug`, `test` and `fuzz` builds of one compiler give one schedule per seed.

Lowering opens the span `lower` and the verifier the span `ir.verify`, one each per function, its argument the
function's symbol index, so a trace of the compiler's debug or fuzz build shows one `ir.verify` per lowered function.

**A clause that answers.** `meta.value_broken`, R-240, needs a clause that never traps, and a trap never unwinds, R-121,
so nothing can catch one. Lowering therefore emits such a clause a second time, in the asking mode, and with it each
function it calls. The mode is one more argument of an instance's canonical key, so `InstanceId`, the disk cache, the IR
hash and a hot patch treat an asking instance as any other. In this mode a function returns its result and a `b1`, true
when it could not answer. Every opcode of the table that can trap gets its test and a `branch` before it: `add` becomes
`add_overflow`, a vector's lane by lane through a `local`; a `divide`, a `shift_left` or a `convert` stands behind the
comparison that shows it cannot trap; a `validated` load becomes a plain load and the comparison with the valid
patterns; a load that may meet an unwritten byte reads the mask where the build keeps one; and a `check` or a `trap`
becomes the branch alone, under `checks = .off` too. The branch leaves through the `cleanup` edges a `return` there
would take, and a `call` tests the callee's `b1` and leaves the same way. No opcode is new. `call_c`, `call_value`,
`asm` and a cycle of calls without `limit depth` have no such test and are R-240's error, found on the call graph before
lowering. An arena grows through the platform's table, so a clause that allocates is that error too. What is left is
`stack`, and `fault` and `memory` from a pointer that was wrong before the clause was asked. The interpreter keeps the
mode as a flag of the frame, and there a site that would raise a trap returns "broken" from its frame, and so does each
frame up to the one that asked: no trap is raised, so R-121's compile error is not met. The cost falls on programs that
ask, one more copy of the clauses they ask about, and every other check keeps its one branch.

### Compile time memory

Memory follows Miri. An `Allocation` is its bytes, a bit for each that says whether it is initialized, and sorted
relocations `(offset, AllocationId)`, all ranges in the evaluation's arena, whose chunks never move. A pointer is
`(AllocationId, u64 offset)`; allocation zero is the null address. An allocation's bytes never move once made, and a
pointer stored in memory or a frame holds its host address, the relocation naming its allocation, so tiered-up code
reads the same bytes, R-345; comparing pointers of two allocations and casting one to an integer are errors, R-290, so
no result reads an address. Sizes, alignment and float rules are the target's, R-080. Reading uninitialized bytes is a
compile time error naming the read. Compile time values, `type`, `scope` and `meta.Code`, are 8-byte handles into the
type pool, never raw structures. The type pool and every interned kind compile time memory can hold are immortal for the
session, R-003, so a handle stored in a memoized constant never names a recycled entry.

Evaluation is on the critical path of checking, because types are built by calls. It runs inside the query that needs
the value, on that query's worker. Each top-level evaluation counts steps, one for each instruction and one more for
each 64 bytes it writes, and bytes against its budget, R-080, and exceeding it is an error with the compile time call
stack. Results are memoized by `(InstanceId, canonical argument encoding)`, R-289, legal because compile time code has
no effects, and each memo entry keeps the steps and bytes its first evaluation charged, which a hit charges again,
R-080. A call is remembered within its evaluation, from 256 steps up, for arguments and results of at most 1024 bytes
each and at most 65536 results, and no longer for a function whose lookups mostly miss. Memoization never defines
identity: a type's identity is its constructing expression's stable key plus its captures, R-071, so the memo, the disk
cache, eviction and the language server can disagree on hits without splitting a type in two. Zig still runs with
comptime memoization off in incremental builds, having defined identity by the call until 0.12.

A constant's allocations serialize into read-only data with relocations, R-070, after the interning walk of R-290. That
serializer is its own fuzz target. Pointers carry their allocation, so comparing or ordering two from different
allocations, or casting one to an integer, is the compile time error of R-290 and never depends on allocation order.

### Null and zero in layouts

The designer's rule: `.none` is never the same as a zero value, except for pointers, where address zero is `.none`.
`type_layout` records the niche, so LLVM and the interpreter read one answer.

| type                            | layout                                              |
| :------------------------------ | :-------------------------------------------------- |
| `*T`, `*mut T`                  | one pointer, never zero, R-254                      |
| `?*T`, `?*mut T`                | one pointer, zero is `.none`, the niche             |
| `?c_fn(...)`                    | one pointer, zero is `.none`                        |
| `?T`, `T` declaring `@niche(value)` | `T` alone, that value is `.none`, R-330         |
| `?u32`, `?f32`, `?b8`, any `?T` | a one-byte tag, then the payload at its alignment, R-330 |
| struct                          | its fields, each by its own rule                    |

`?u32` is therefore 8 bytes, and `.some(0)` and `.none` differ in their tag. The one other niche is a type's declared
`@niche(value)`, R-330: a union of two variants, one without a payload, over such a type uses it, so `?Index(T)` and
`?Handle(T)` cost no byte, R-379, R-187. No niche is inferred: one in `?b8` or an enum would make `size_of` depend on
invalid-value analysis, and C layouts must stay predictable. A `?*T` from C binds directly, R-057. `meta.zero(T)` writes
zero bytes only where every byte's zero is a declared value; for a pointer field that is impossible, so `meta.zero` over
a type holding `*T` is a compile error naming the field.

`meta.zero` over any `?T` whose payload is not a pointer, or over a `Result`, is a compile error, "write `.none` or a
value", and so is a struct holding one, naming the field, R-117. `meta.default(T)` takes a declared default first and
falls back to `meta.zero` only where none is declared.

## Language items

The compiler finds a declaration of `language` or `std` only by its `@lang(.name)` mark, R-401, or by its `@intrinsic`
name, R-247, and the two tables below are every such crossing. `crates/frontend/src/lang.rs` holds the rows and the
scalars' native conversions. The checker, in `check/signatures.rs`, checks each item against its row when its declaring
file loads, one of the library when the compiler first asks for it, its kind and signature included, and reports a
duplicate or mistyped item as an error at the declaration and a missing one where the compiler first needs it, naming
the row. `check/types.rs` and `check/union_conversions.rs` hold the native implementations of the relations, inside the
type checker's line budget. A `@lang` mark outside `language` and `std` is an error at the mark. The native column says
what kind each is: a `mirror` is a native implementation of the item's `std` body, since `widen`, `types.converts` and
`types.subtype` run per node of overload resolution from P2, before P3's interpreter, and the scalars' literal hooks per
literal; `layout, no body` is `std.Context`, laid out by one whole-program query, R-175; `supplied` is a type `lang.rs`
builds and names itself, since a member of it is a reserved word, R-122, so no file declares or marks it and a
declaration of its name in its scope is a duplicate. The `language_item` fuzz target holds each `mirror` equal to its
`std` body, and `tests/frontend/lang.rs` runs it, on generated types and literals, natively against a hand-written
oracle from the phase each native lands, the scalars' literal conversion from P0 and the relations from P2, and against
the interpreted `std` body from P5, when the `meta` primitives those bodies read land, R-247; `std.Context`'s layout is
tested by a fixture reading each field's offset through `meta.fields`, R-200. A test, still to be written, fails when
R-401's list, this table and the rows of `lang.rs` differ.

Not items, though prose suggests it: `walk`, `next`, `Propagating`, `propagated`, `observe`, `#resource.Release`,
`#bench`, `#invariant` and the `std/types` tower, which only `std` code names. The compiler resolves four attached
functions by name, as calls on the operand's or the return type, never as items: `from_residual`, R-236, a shape's
`induced`, R-237, a tag type's `check`, R-175, and a tag's `label`, R-064; `walk` and `next` are called by `std`'s
`for`, never by the compiler. `void` and `noreturn` are items, since the compiler builds both: a function without `->`
returns `void`, and `return`, `break`, `continue` and a `loop` without `break` have type `noreturn`; the rules of R-060
and R-115 hold for every struct without fields and every union without variants alike.

| item              | declared in                                    | compiler use                                                                              | contract                                                          | native    |
| :---------------- | :--------------------------------------------- | :---------------------------------------------------------------------------------------- | :---------------------------------------------------------------- | :-------- |
| `void`            | `language/core` `void`                         | result of a function without `->`; end of a `Result(void, E)` body, R-035, R-115          | struct without fields                                             | no        |
| `noreturn`        | `language/core` `noreturn`                     | type of `return`, `break`, `continue` and an endless `loop`, R-060                        | union without variants                                            | no        |
| `branch`          | `language/core` `Branch(T, R)`                 | early return of a postfix operator, R-036                                                 | union with `.proceed: T` and `.stop: R`                           | no        |
| `option`          | `Option(T)`                                    | `.none` as `?_` in pass one; `?T`                                                         | union `some` (`@implicit`), `none`, in this order                 | no        |
| `result`          | `Result(T, E)`                                 | inferred error sets, R-253; end of a `Result(void, E)` body                               | union `value` (`@implicit`), `error`                              | no        |
| `error`           | `std/error` `error.Error`                      | top of the error lattice: `Result(T, _)` inference, R-253; native `converts`, R-279       | struct; every error union converts to it                          | no        |
| `trace`           | `std/error` `error.Trace`                      | laid into every anonymous union, R-213; read by `meta.trace` and `meta.trace_set`        | struct of the ring index and generation, R-242                    | no        |
| `string`          | `String`                                       | type of `"..."`, `switch` over text, R-106, R-111                                         | struct of a `*u8` start and a `meta.Count` count, valid UTF-8, R-107; not `Plain`, R-331 | no |
| `string_switch`   | `language/core` `string_case_find`             | finds which `case` a text is, R-111, in the table the checker builds, whose slots hold a case's FNV-1a hash, the start and the end of its bytes, and its index | `fn(text: String, cases: String, longest: u64, table: Slice(*u32)) -> u32`, `0xFFFFFFFF` for a text that is no case | no |
| `c_longdouble`    | `language/core` `c_longdouble`                 | C's `long double`, which clang passes in the target's own format, R-303, R-304            | `@opaque` struct of one field, `meta.c_type("long double")`, R-304 | no        |
| `char`            | `language/core` `char`                         | type of an unplaced character literal, R-100, R-261; character range patterns, R-212     | struct of one `u32` field, `@niche(0x110000)`, R-108             | no: the compiler writes a character literal's scalar value into its field; `char` meets no `IntegerLiteral`, R-100 |
| `slice`           | `Slice(P)`                                     | overlap of `*mut` arguments, batch receivers, `meta.tagged`'s result, R-087, R-185, R-248 | `start`, `count`                                                  | no        |
| `literal_struct`  | `(.{ _ })` on a type                           | every `.{ }`, R-280                                                                       | macro over `meta.Literal`; `meta.storage_literal` never re-enters | no        |
| `integer_literal` | `IntegerLiteral.from_integer_literal`          | untyped integer to `T`, R-310                                                             | `fn(value: meta.Integer) -> Result(Self, literal.Error)`          | `mirror` on the scalars |
| `float_literal`   | `FloatLiteral.from_float_literal`              | untyped float to `T`, R-310                                                               | `fn(value: meta.Number) -> Result(Self, literal.Error)`           | `mirror` on the scalars |
| `widen`           | `widen`                                        | the one implicit conversion, R-279                                                        | `@implicit` over `types.converts`, its trailing `site` the wrap site | `mirror`  |
| `converts`        | `types.converts`                               | second tier, R-282                                                                        | `fn(from: type, to: type) -> b8`, coinductive                     | `mirror`  |
| `subtype`         | `types.subtype`                                | `$T` binding, R-120                                                                       | as `converts`                                                     | `mirror`  |
| `fallible`        | `Fallible.is_failure`                          | `defer(.error)`, R-056                                                                    | `fn(value: *Self) -> b8`                                          | no        |
| `sendable`        | `Sendable`                                     | induced by `@synchronizes`, R-250                                                         | shape                                                             | no        |
| `context`         | `std.Context`                                  | hidden parameter, R-315; fields from tags, R-200, R-175; a field held only at its default is a constant in `release`, `bench` and `profile`, R-224 | struct; fields `#context.Field`, `#context.State` | `layout, no body` |
| `root`            | the executable root by mode, R-248             | entry symbol                                                                              | `fn(mode: build.Mode)` calling `main`, test or bench root         | no        |
| `location`        | `meta.Location`                                | `meta.caller()` defaults, R-063                                                           | struct of file, line, column, function                            | no        |
| `trap`            | `meta.Trap`, `@crash_handler`                  | every trap, R-121, R-208                                                                  | struct of R-121's members; handler `fn(trap: *meta.Trap) -> noreturn` | no    |
| `trap_kind`       | no file; named `meta.TrapKind`                 | every trap's kind, `meta.check`, `meta.trap`, R-121                                       | closed enum of R-121's kinds in its order, `limit` among them     | `supplied` |
| `type_kind`       | no file; named `meta.Kind`                     | result of `meta.kind(T)`, R-279                                                           | union of the kinds, `.pointer`, `.union` and `.distinct` among them | `supplied` |
| `code_kind`       | no file and no name                            | `kind` of a `meta.Code`, R-255, read by the prelude's `else`, R-061                       | closed enum of R-255's kinds, `.block` among them                 | `supplied` |
| `node_kind`       | no file and no name                            | `kind` of a `meta.Node`, R-244                                                            | closed enum of the statement and expression kinds                 | `supplied` |
| `precedence_group` | no file and no name                           | a group's name in a `meta.precedence_groups` literal and in `@precedence(group)`, R-269   | its members the groups the literals name, `.and`, `.or` and `.not` among them; read by the syntax pass, never evaluated | `supplied` |
| `boundary`        | `testing.boundary`                             | sound trap target in `test` and `fuzz`, R-334                                             | one function per run                                              | no        |
| `test`            | `std/test` `testing.Test`                      | doc examples as tests, R-009; tests per function in `nya query tests`, `holes` and the language server, `nya test affected`, R-216, R-340, R-351 | the tag type | no |
| `test_tag`        | `language/core` `test`                        | the functions `nya test` runs, R-009, R-443 | tag struct without fields | no |
| `tag_key`         | `language/core` `tag.Key`                      | stable symbol of `const _`, R-064, R-025                                                  | tag struct without fields                                         | no        |
| `precedence`      | the `language/core` `const` whose value is a `meta.precedence_groups(.{ ... })` literal | read as data by the syntax pass, R-269 | the literal, never evaluated, resolved or typed: the checker skips this item's value, so `meta.precedence_groups` is no declaration | no |
| `gpu_*`           | `std/gpu` marks, `@gpu.layout` among them      | the SPIR-V backend reads the resource marks; `@gpu.layout` gives a struct its std140 or std430 layout on the CPU too, computed by `layout_make` of `std/gpu`, private to it, whose result, a `meta.Layout` or the diagnostic at the field, the compiler gives `meta.struct_make`, R-092, R-252 | marks | no |

### Intrinsics

A function or type marked `@intrinsic("name")` has no `std` body, R-247; its name is one of the forms below, and the
checker checks it as it checks items: a name the table does not list, or a signature its row does not give, is an error
at the declaration, as a missing item is, R-401. A type whose values the compiler builds or reads is such a handle, its
fields and constructors intrinsics, so the compiler reads no `std` layout. A struct or an enum that an intrinsic returns
whole stands in the row of `meta` results: `std/meta` declares it as the row says, and the checker checks its fields'
names and types as it checks a signature. `meta.same` is the one address comparison, lowering to `equal` on `ptr`,
R-110. A new name is a row change and a dated decision.

| family             | names                                                                                       | declared in  | implemented by                                           |
| :----------------- | :------------------------------------------------------------------------------------------ | :----------- | :------------------------------------------------------- |
| scalar operations  | `<scalar>.<opcode>` for each arithmetic, bitwise, comparison and `convert` opcode of nya IR, `u32.add`, `s64.compare_less`, `f32.float_multiply_add`; a conversion is named by both classes, `<source>.<opcode>.<target>`, `f64.convert_truncate.s32: fn(value: f64) -> s32`; `add_wrap`, `subtract_wrap` and `multiply_wrap` behind `+%`, `-%` and `*%`, R-116; `negate` of a signed integer behind its prefix `-`, `s32.negate: fn(value: s32) -> s32`, R-116, the one name without an opcode of its own, `subtract` of the value from zero; the `convert_` opcodes behind `std/convert`, R-031, and the `_overflow` ones behind `math.add_checked` and its siblings, R-032; an `_overflow` intrinsic returns a tuple, `u32.add_overflow: fn(left: u32, right: u32) -> (u32, b1)`, R-213; an `equal`, `not_equal` or `compare_` intrinsic returns `b8`, R-030, its opcode's `b1` widened, `u32.compare_less: fn(left: u32, right: u32) -> b8`; the vector `==` and `!=` of R-045, `math.all` and `math.any` over `reduce_and` and `reduce_or` of a lane compare | `language/core` | that opcode on the scalar's machine class, R-116, R-347; the interpreter alike |
| atomics            | `atomic.load`, `atomic.store`, `atomic.rmw`, `atomic.compare_exchange`, `atomic.compare_exchange_weak`, `atomic.fence` | `std/atomic` | the atomic opcodes, R-297 |
| volatile           | `volatile.load`, `volatile.store`                                                           | `std/mmio`   | a load or store LLVM keeps, R-181                        |
| target features    | `cpu.<arch>.<instruction>`, `cpu.x86.popcnt`, `cpu.arm.crc32`; `cpu.cycles`, the cycle counter `context.profiler.now()` reads, R-134                               | `std/cpu`    | that instruction, under the function's target features, R-232 |
| `meta` primitives  | every bodiless function of `std/meta`, `meta.fields`, `meta.element`, `meta.storage_bit`, `meta.storage_bit_set`, `meta.tagged`, `meta.trap`, `meta.check`, `meta.require`, `meta.hole`, `meta.tail_call`, `meta.trace`, `meta.trace_set`, `meta.is_structural`, `meta.same`, `meta.address`, `meta.address_order`, `meta.type_info`, `meta.pointer_cast`, private to `std/meta`, `meta.in_shader`, callable from `std` alone, R-095, among them | `std/meta`, `meta.c_fn` and `meta.c_type` in `language/core` | the interpreter; `meta.element`, `meta.storage_bit`, `meta.storage_bit_set`, `meta.trap`, `meta.check`, `meta.hole`, `meta.tail_call`, `meta.same`, `meta.address`, which has no value at compile time, R-327, `meta.address_order`, `meta.pointer_cast`, `meta.trace` and `meta.trace_set` also lower to nya IR, the last two as a field load and store of the union's trace handle, R-213; so do `meta.value_broken`, a `call` of the clause's asking instance, `meta.unwritten`, a `local`, and `meta.field_set`, a `store`, R-240, R-247, R-267, R-277 |
| files              | `file.embed`                                                                                | `std/file`   | the checker, over the bytes the loader read, R-105       |
| `meta` types       | `meta.Code`, `meta.Expression`, `meta.Pattern`, `meta.LoopBody`, `meta.Limit`, `meta.Literal`, `meta.Program`, `meta.Span`, `meta.Scope`, `meta.Local`, `meta.Integer`, `meta.Number`, `meta.Edit`, `meta.Node`, `meta.Operator`; `literal.Error` | `std/meta`; `literal.Error` `language/core` | compile time handles, R-067, R-160, R-245, R-255, R-268, R-310; the `meta.Expression` of `meta.value_broken` also a text and a span at run time, R-240 |
| `meta` results     | `meta.Use := struct { span: meta.Span; user: meta.Declaration; field: ?String; }`, `field` the field that the same word names in a `.{ width }`; `meta.Body := struct { statements: Slice(*meta.Node); expressions: Slice(*meta.Expression); stores: Slice(*meta.Expression); }`, R-244; `meta.Origin := enum u8 { own; handed; foreign; }`, what the handle field `meta.Expression.origin` gives, R-244; `meta.Written := struct { form: String; span: meta.Span; sign_span: meta.Span; operands: Slice(**meta.Written); type_span: ?meta.Span; expression: ?meta.Expression; callee: ?meta.Declaration; expected: ?type; reads_expected: b8; }`, a piece of a body as it was written, before any template was expanded, R-268, `expected` the type its place states and `reads_expected` whether that type had a part in what stands there; `meta.TypeInfo := struct { name: String; size: u64; alignment: u64; marks: Slice(*meta.Mark); tags: Slice(*meta.Any); fields: Slice(*meta.FieldInfo); variants: Slice(*meta.VariantInfo); element: ?*meta.TypeInfo; }`, `meta.FieldInfo := struct { name: String; type_info: *meta.TypeInfo; offset: u64; marks: Slice(*meta.Mark); tags: Slice(*meta.Any); }`, `meta.VariantInfo := struct { name: String; type_info: ?*meta.TypeInfo; marks: Slice(*meta.Mark); tags: Slice(*meta.Any); }`, `meta.Mark := struct { name: String; }`, its `arguments` from P5 on, and `meta.Any := struct { pointer: *u8; type_info: *meta.TypeInfo; }`, which a literal or a write outside `std/meta` is refused, R-072, R-225; `meta.Tagged := struct(Tag: type) { target: meta.Declaration; tag: *Tag; }`, `meta.Declaration := @opaque struct { symbol: String; }`, its stable symbol, R-025, and `meta.Diagnostic := @opaque struct {}`, the members of both from P5 on, R-160, R-175 | `std/meta` | what `meta.uses(declaration) -> Slice(*meta.Use)`, `meta.body(function) -> meta.Body` and `meta.written(function) -> Slice(*meta.Written)`, over a `meta.Scope` too, return, built by the checker for `@check` functions, R-244 to R-246; beside them `meta.names_bound(scope) -> Slice(*String)`, every name a file declares or binds, once each; the five of R-225 what the constant `meta.type_info(T)` points to is made of, *Descriptions of types*, and `meta.Tagged` an entry of `meta.tagged(Tag) -> Slice(*meta.Tagged(Tag))`, *Tagged declarations* |
| `build`            | `build.Message`, `build.Mode`, `build.Target`, `build.Plan`, `build.mode`, `build.target`, `build.metadata`, `build.plan`, `build.executable`, `build.caller_package`, the `next` of `build.messages` | `std/build` | the build loop and the build options, R-197, R-260 |
| bench              | `bench.keep`                                                                                | `std/bench`  | an optimizer barrier, R-167                              |
| GPU                | `gpu.spirv`, `gpu.wgsl`, `gpu.shader_info`, `gpu.pipeline`, `gpu.trap_sites`, `gpu.sample`, `gpu.sample_level`, `gpu.load`, `gpu.gather`, `gpu.store`, `gpu.size`, `gpu.level_count`, `gpu.ddx`, `gpu.ddy`, `gpu.fwidth`, `gpu.discard`, `gpu.atomic_add`, `gpu.atomic_max`, `gpu.atomic_min`, `gpu.atomic_exchange`, `gpu.atomic_compare_exchange`, `gpu.workgroup_barrier`, `gpu.storage_barrier` and, for `std/math`, `shader.absolute`, `shader.square_root`, `shader.sine`, `shader.cosine`, `shader.tangent`, `shader.arcsine`, `shader.arccosine`, `shader.arctangent`, `shader.sine_hyperbolic`, `shader.cosine_hyperbolic`, `shader.tangent_hyperbolic`, `shader.exponential`, `shader.exponential_2`, `shader.logarithm`, `shader.logarithm_2`, `shader.floor`, `shader.ceil`, `shader.truncate`, `shader.round_even`, `shader.power`, `shader.arctangent_2`    | `std/gpu`, `std/math` | the SPIR-V backend and naga, R-090 to R-094; `gpu.trap_sites` the entry's table of checks, over which `gpu.trap_read` is nya, R-091; the builtins behind `std/gpu`'s and `std/math`'s functions, whose CPU run is nya, R-092, R-095 |

An intrinsic with an effect is declared `.{ effect = true }`, R-247: atomics, volatile access, `meta.trap`,
`meta.check`, `meta.storage_bit_set`, the cycle counter, `cpu.cycles`, `bench.keep`, the `next` of `build.messages`, and
on the GPU `gpu.store`, `gpu.discard`, its atomics and its barriers; `#pure` and R-130 read that flag.

### Descriptions of types

`meta.type_info(T)`, R-225, is the address of a constant that no source declares: an instance over `T` of one
declaration that `meta.TypeInfo` holds, so each type has one and the identity of an instance finds it.
`frontend/meta.rs` writes its value without running code, as a constant number of objects however many members the type
has: the description, one text with every name, and the rows of the members, the marks and the tags. What it says of
another type is a reference to that type's constant, and a tag's value one to the constant of the tag, R-073, so the
value of each depends on its own type alone and a struct that points to itself is a reference and no circle of queries.

A constant that the compiler writes, and a tag, is a named constant, `check::is_named_constant`: whatever refers to one
holds its stable symbol, R-025, and never its value. The interpreter reserves the storage of one where it first meets a
reference and writes the bytes there when something reads them, so descriptions that refer to each other end, and a
constant that nobody reads costs its address alone. `constant_data` lays out the objects of one constant and no other,
with a relocation by symbol for each reference, so the work is one layout for each constant in the program, in a circle
of types too.

In nya IR such a reference is a symbol of the kind `SymbolKind::Constant`. The first LLVM module of the file whose
function reads a constant first, in the order of the program, defines it and all that it refers to, and every other
module declares it. A function's hash, R-017, names a constant that the compiler writes and does not hold its value,
since a value that changes is written anew in the module that defines it. The dump of `codegen` lists the constants that
a module defines.

### Tagged declarations

`meta.tagged(Tag)`, R-175, reads a constant that `meta.Tagged` holds, one for each tag type, as *Descriptions of types*
has it for types. Its type is `Slice(*meta.Tagged(Tag))` whatever the set holds, so the check of a body that reads it
asks for no list. The set comes in three steps, each a query over flat rows:

1. `scope_tagged(file)` lists the tags of a file, each with its type and the declaration it stands before, which a body
   edit leaves equal.
2. `tag_types` sorts the files by the types of their tags, one search for all sets, and `file_tagged(file, Tag)` gives
   the declarations of one file with such a tag, in the order of their stable symbols, which lie in one text.
3. The constant's value merges the files' rows and refers to each tag's own constant.

The check ahead asks for `scope_tagged` and `file_tagged` in batches over the files, on all threads, once the bodies
have named the sets that the program reads. An edit that tags a function makes the rows of its file and that value
again, and then what a body or a constant read from it, and no signature but the new one.

`Evaluation::reads_tagged` says whether an evaluation loaded such a constant, itself or through a constant that did. A
count of a type and an argument of an import, R-229, that read one with it set are errors where they stand.

## Overload and return-type resolution


R-186 lets any name overload by parameter types or return type, with exactly one fit or an error, and no ranking.
Operators are functions, R-192, so `+` on integers goes through the same resolver as a user's `Price.(_ + _)`; integer
operators are `@intrinsic` overloads attached in `language/core`. Resolution runs two passes over an expression, as
Ada's does, R-282, and never backtracks.

- A use's overload set is found by its name when the use is checked: a plain name's declarations in
  `scope_declarations`, a method's attachments on the receiver's type, R-185, R-222, an operator's on each operand's,
  and the free operators visible in the scope, those declared there or imported directly, R-192. It is no query of its
  own: each file's attachments are one, sorted by name, and a set of them is a range read from it.
- An operator's set holds the attachments of every operand's type, R-192, not only the first's, so an attached operator
  whose first operand is another type is still found, and the visible free operators. An operand of type `*T` or `*mut
  T` brings `T`'s attachments as a receiver does, R-185, R-283. An operand that is an untyped literal contributes the
  attachments of the built-in scalars in its class; a distinct type in the class joins only when another operand names
  it, since the class is a predicate and is never enumerated.
- A function literal without parameter types and a name written as a value are postponed, R-313: pass one skips
  them, and once the other arguments and the expected type leave one candidate, or several with one function type
  at that position, the literal is checked once against it. So the resolver never checks a body per candidate.
- Pass one runs bottom-up. Each node gets a `Candidates` value: a sorted list of type patterns, one `TypeId`, a small
  sorted set from a return-overloaded call or a reading and writing pair, or a pattern with holes a free `$T` leaves,
  `?_` for `.none`, which pass two unifies with the expected type, plus at most one literal class such as "any integer",
  held as a predicate. A candidate fits when each argument's set holds its parameter's type exactly, or the argument is
  an untyped literal the type holds, R-261, or, for an operator whose two operand sets are each one known type, the join
  of the two, the one operand type the other widens to, R-031, an error where neither widens to the other, so
  `u16 * f32` is `f32` and `u32 * f32` an error; vectors never widen. An inferred `.{ ... }` or `.name` removes the
  candidates whose parameter type it cannot build, a candidate whose compile time `requires` entries fail drops out, an
  entry that traps or passes its budget there is a hard error, R-186. A `$T` binds by equality, then through
  `types.subtype`, so `Slice(*$T)` binds a `Slice(*mut u32)` with `T` as `u32`, then through a union's implicit payload,
  outer first, and never through `types.converts`, which is checked once `$T` is bound, R-120. Set intersection on
  sorted arrays is linear.
- How an argument is judged is one design, and no form of argument has a rule of its own. An argument is one of three:
  - Typed: it has one type, or the several that a use gives, a reading and writing pair among them, R-278. The types of
    all arguments of a use lie in one flat list, a range for each argument, with no limit on their count.
  - Open: its own literals leave its type to its place: a number, a string, `true`, `.none`, `.{ ... }`, a shift of a
    number, R-116, a tuple with such a part, an `if`, a `switch`, a `loop` or a labelled block all of whose values are
    such, R-061, an operator of the language over untyped operands that such branches keep from folding, R-261, and a
    call whose result names a compile time parameter that only such an argument or nothing binds, `id(3)` and `none()`.
    Its typed parts are checked once, before the choice, and only what is open waits.
  - Postponed: a function's name or a literal without parameter types, R-313, which takes no part. As a part of a tuple
    or the value of a branch, where no `$` parameter takes it, a function of one type is typed, and one of several or a
    generic one open.
- An open argument answers two questions, and nothing else is asked of it: whether it takes a type, and how, exactly or
  by a conversion; and its default type, R-261. A literal answers by its number, a tuple by each part, a join by each
  value, an operator by each operand, a call by its own candidates under that type as what its place wants. An answer of
  a call is kept by its use and the type asked, so a nest of calls is asked once for each type and never once for each
  path to it.
  A receiver and a call that is an operand take their default at once, R-261, since the type that a place wants reaches
  through neither, R-282. Branches that are an operand are untyped as a number is, R-061: they take the type of the
  operand beside them, and where that is untyped too the operator is open as they are, `let half: f32 = 0.5 * (if c {
  1.0 } else { 2.0 });` being an `f32`. Its default is that of its operands, `f64` where one is no whole number,
  whichever side it stands on, and a comparison takes it at once, since its own type is a `b8`. A shift is open with
  them, `let bit: u8 = 1 << (if c { 2 } else { 3 });`, and has no default, nor has an operator over one, since no signed
  number shifts, R-116, so without a place it is the error that `1 << n` is. A division of whole numbers takes no
  float, `let half: f64 = ({ 5 }) / 2;` being in error, since `5 / 2` folds to 2 in every place and a division of floats
  is another number, 2.5. The operators below an open one are walked
  in the order that they were added, without recursion, since a chain has any length.
  Branches with a call in them that may have several types are no literal: they have those types, less the ones that
  another branch does not take, and are judged by them as the call alone is, as an argument, an operand or the source of
  a conversion. So a bare `$T` reads a pointer that a block gives, R-283, an argument binds before what follows it, and
  `2 - ({ make() })` waits for its place as `2 - make()` does. Where no candidate takes one of those types, or several
  are left once the literals have their defaults, branches meet in the type that their values have by default, and pass
  as a value of it. A call alone has no such type and is in error there, R-282. As an operand, branches with a call
  whose result only its place tells have their default, `small - (if c { id(3) } else { 1 })` over a `u8` being an `s32`
  as `small - id(3)` is.
- The value of a branch is read as an argument is. Where a branch has a type, the open values of the others take it as
  they would a parameter's, and a `.name` that this type does not have makes it `?T`, R-120. Branches that are the value
  of a branch count as those of one join do, so where a `.name` is among them they wait with their typed values and pass
  their type on, and `if c { v } else if d { .none } else { v }` is what its three values are as arms of one `switch`.
  Where neither a branch nor a default says one, the first value that turns out to have a type says it for the others,
  so branches are in error only where one of their values is, whose own error says why. An open value waits in its
  block, its row kept free, until all branches are read. One that holds a `.{ ... }` waits only where its block declares
  no name, since its own check would look them up when they are gone; elsewhere the literal needs its type written.
- A candidate is judged in this order, R-084, and drops out at the first that fails: the count of its parameters; the
  typed arguments and what has a type in an open one, left to right, each binding the `$T` it meets first; what the
  place wants, for what the result names; the open arguments, those with a call in them first, R-084, each a `$T` still
  free by the default that the open arguments of that `$T` join in as branches do, so `pair(3, 2.5)` over `fn(a: $T, b:
  T)` is an `f64` as `3 + 2.5` is and `pair(3, some(3))` a `?s32`; the postponed ones; that nothing is left unbound,
  else it is a misfit as any other, never a stop; that each open argument takes its parameter's type; the clauses. A
  parameter that writes `$T` again binds by equality alone, so `fn(a: $T, b: $T)` never widens; a signature keeps a bit
  for each parameter that does, the last of its 128 for all from there on, which then widen only where the call converts
  them. One that writes the bound `T` is judged as the type it is bound to, by the conversions of the second tier too,
  R-279. Until P5 a `.{ ... }` that is to bind one itself, the anonymous struct of a `$T`, R-102, or the count of an
  `Array($T, $count)`, R-051, ends the check as what is not supported yet.
- An index over a range gives a reading and a writing view, and both stay as types of the argument where the receiver
  can be written. Pass two takes the writing one only where the place takes no other: "anything else reads". That is a
  default of the reading view, taken over the whole expression after the places have dropped what they do not take and
  before a literal takes its default. Where the receiver cannot be written the fit is the one that is unwritable, and
  the error names the receiver, "`values` must be `let mut`". A field of a view is of the view that its place takes,
  `values[..].start` for a `*mut T` of the writing one, so it waits with the index as a use of its own. The two views
  are one type to a conversion, `Slice(*T)` into a `?Slice(*T)`, and to an error, which names the reading one. No other
  reading and writing pair is, R-282: it fits exactly, its receiver picks between two whose results differ, and an error
  names both.
- An operator that no declaration writes is a candidate as one that a program declares: the operators that a distinct
  type inherits, R-033, with that type in the place of its base, the language's own over vectors and matrices, R-045,
  and the comparisons of an enum, R-110, each over the types its operands may have. One that is attached to the type and
  takes the operands stands in its place, R-033, a `*mut T` passing to its `*T` included. A free one over the same
  types, each read through its pointer, stands in the place of an enum's comparison. Beside an inherited one, which is
  attached, the use sees both and is the error of R-192. Over vectors and matrices the language's own is taken and a
  free one is not seen, unless an operand waits, where the free one is taken; R-192 wants the error there too,
  `docs/TODO.md`. So `k * k` over a distinct type finds the inherited one beside a declared `(_ * _)` as `make(1) *
  make(1)` does, whether an operand waits or not.
- An argument of `noreturn` passes every parameter exactly and binds a `$T` only after all others, R-061. A clause that
  does not hold over it is judged again with the error in the place of each type that only such an argument binds, which
  leaves the entries that name that type open and judges the others. Where the fits are several, one of them has such an
  open entry, or an operator has none, `uses_end` takes the tree of the use apart instead of choosing: the arguments
  before that one become the statements of a block whose value it is, and those behind it are rows that nothing
  evaluates, each checked by itself, so a call among them that fits several ways is in error. A callee of `noreturn` is
  `N0017`, and its arguments are checked as those of any callee that is no function.
- What a choice costs: each candidate reads each argument's types once, so a use costs the candidates times the types
  its arguments may have, and an open call costs that once for each type it is asked for. All lists are on loan from the
  worker's pools, R-378, which a process fills for one kind of item when a program first needs it, so a use calls the
  allocator only where a body holds more at once than any before it.
- A node's fit is tried in tiers, each only when the one before left no candidate: exactly, an argument read through one
  pointer and a receiver passed by its address included, R-283, R-185; an operator's operands joined; the conversions.
  Each node that nothing fits is an error of its own, in evaluation order, and a use over an operand already in error
  says nothing, R-142. An operator that a literal's class alone brings beside an operand of a known type fits exactly or
  not at all and is never named, so `count + 1` meets only `u32.(_ + _)`. A use with one fit over arguments that are
  known is the call at once; any other waits for its place, its fits kept.
- Pass two runs top-down. The expected type, from an annotation, a parameter or a field, picks one result type and with
  it one candidate at each node; it never reaches through an operator to widen its operands, so `let t: u64 = a * b`
  over two `u32` multiplies as `u32`, then widens. With nothing expected, mixed widths take the wider operand type, and
  a reading and writing pair that differ only in pointer mutability takes the reading one unless the place is written or
  demands `*mut`, R-278, before any literal defaults; a parameter that takes the results of both, where they differ, is
  the error at that argument. The pass counts derivations, not candidates, so one candidate two choices below it reach
  is ambiguous: the error stands at the expression's root call, each use where the derivations differ a secondary span.
  Where several candidates remain and only untyped arguments tell them apart, a use among them counting through its own
  arguments, those arguments take their defaults once over the whole expression and the filter runs again over the fits
  already found, for calls and operators alike, R-261. A set left with zero, or with two or more, is an error naming the
  candidates, so `let start := origin();` over two return types fails and `let start: Transform = origin();` resolves; a
  pair whose members both fit is the error whose fix states the reading type. The expected type comes from the statement
  alone; no later statement reaches back.
- Conversion never picks among exact fits. Every implicit conversion is one `@implicit` application, never a chain: the
  prelude's `widen` over `types.converts`, which holds numeric widening, R-031, `*mut` to `*`, R-283, an error union's
  widening, R-253, and the wrap of R-120, or one an imported scope declares, R-279. Once the choice is made it applies
  at R-120's coercion sites. It is also the second tier, tried at a node only when no candidate fits that node exactly,
  decided per node so the brute-force differential can check it locally; there an exact payload wins over a widened one,
  and two inexact ones are an error naming both. Two scalar operands of types that join neither way never widen there,
  R-282, a shift's count excepted, and the value a shift moves keeps its type, R-116. An untyped literal takes its
  parameter's type in the one overload that fits, so `3 * price` resolves to `fn(count: s64, price: Price)`.
- Defaulted parameters count in arity: a call leaving out trailing defaults fits every overload whose remaining
  parameters all have defaults, and two such fits are the ordinary error.

The cost is O(n * k^2) for n nodes and overload sets of size k: each node's set is built once bottom-up and narrowed
once top-down, so sets never multiply along a chain, and `values[..][1..]` costs a constant per link, not 2 to the power
of the links. That is polynomial by construction, with no step budget, where Swift's solver searches combinations and
goes exponential; it holds because postponed arguments, R-313, keep out the one input that makes C#'s resolution
NP-hard, a literal typed by its candidate. A generic body whose parameters carry shapes resolves once at its definition,
R-084, and its instances only lay out; a body without shapes, the copies of an `unroll for` and the arms of a compile
time branch over `T` resolve per instance, each within the same O(n * k^2) bound. Shape defaults come from an index from
each name to the shapes that default it, and `type_meets(type, shape)` is a memoized query, R-223, a constructor keyed
by its generic declaration and fixed arguments, R-373. `types.subtype` and `types.converts`, the relations `std/types`
writes, R-279, run natively as language items, R-401, plain functions over `TypeId`s held equal to their `std` bodies,
with an `a == b` fast path, then a scratch table over (from, to) pairs of `TypeId`, What the queries keep, cleared after
each call site's resolution, coinductive on a pair reaching a recursive named type, charged to the step budget, never a
salsa query per pair. Measured 2026-12-22 over 4M pairs of generated types: a memo entry costs 109 instructions against
63 to recompute a shallow relation, and a salsa memo hit 44 to 284 ns against about 12 ns (design repo:
`experiments/bench-data/REPORT.md` 4); but a union whose implicit payloads are unions with implicit variants makes the
wrap search visit 2^depth unions without the memo, a diamond of depth 16 costing 128M instructions against 93k with it,
and a recursive `List(*mut u32)` into `List(*u32)` 3400 per site against 2700 (design repo:
`experiments/types-impl/REPORT.md`). Sets are small; a `std/check` lint warns above 16. A per-body
`FxHashMap<(OverloadSetId, ArgumentKey), DeclarationId>` caches repeated resolutions from P5 on, whose instances repeat
them. Return-type overloads land in P6, after parameter overloads in P2, so the overload fuzzer and the frontend budget
measure the parameter half first; indexing's reading and writing pair is chosen by place from P1b, Plan.

## The message loop (compiler side)

Jai's metaprogram calls `compiler_begin_intercept` and reads `compiler_wait_for_message` until the build ends. R-260
keeps the loop and drops what breaks analysis: Jai's `add_build_string` and any declaration insertion into existing
code, R-074. A handler observes the compilation and answers with data: diagnostics, `Builder` requests and generated
scopes, R-243. Tag checks, R-175, and `@check` functions, R-246, are handlers of the same loop, run by the compiler
beside the build's own, so every check is one mechanism. What a handler sees, in what order and what it may do is
R-260; below is how the compiler delivers it.

The loop as a project writes it is the example under The build's message loop, in Toolchain and build.

Three more messages are added within R-260's order once a handler in the port needs one: `.import(meta.Import)` after
each `.file`, `.embedded(meta.Embed)` when a constant reads a file, and `.generated(sizes)` after code generation and
before `.linked`, carrying function and data sizes for size budgets.

### Canonical order

Workers finish out of order, so `crates/frontend/src/build_loop.rs` keeps a reorder buffer keyed by R-260's order:
the round, 0 for the first and one more for each round that a scope added at or after a `.checked`, or a pending
file's import, starts, a pending file sorting first in its round by its index in the import walk; then message kind
rank, the diagnostics of `@check` functions ranked after the `.checked` they run at, `.linked` and `.complete` ranked
after every round; then for `.file` and `.declaration` the file's index in the depth-first import walk and the
declaration's index in its file; then generic instances and constructed types by stable symbol, R-025; then diagnostics
by file, line and column. A generated scope's declarations, R-243, added before its round's `.checked`, sort right after
the message that added it: that message's key extended by each declaration's index in the scope. One added at or after a
`.checked` opens the next round, where it sorts by the adding message's key extended the same way. A message is released
once every smaller key is done. The keys use only stable keys, never interned id values, so the stream is identical
across thread counts, seeds, cold and incremental builds, `nya build` and `nya lsp`.

A message is 16 bytes, a kind and a handle. `meta.body`, R-244, and the other reads go through salsa when the handler
calls them, and each read is recorded as a dependency of the loop.

### How it runs

The loop is ordinary compile time code in the interpreter, on one dedicated `build-loop` thread per executable. The
iterator's `next` over `build.messages` is an intrinsic that suspends the interpreter; its frames live in the
interpreter's heap arena, as under The compile time interpreter, so no language coroutine is needed. Workers never wait
for the loop. A file importing a generated path is pending: the loader sees the path in its import line, leaves the
file out of the round's walk and enters it in the round after the one whose handler added the scope, R-260, so the
reorder buffer never holds a message that waits on a later one and the loop cannot deadlock. A pending import no
handler has added by the last round, a cycle of pending imports included, is the missing-import error. Before a scope
added in round `n` is delivered, the loop compares its tags with the `meta.tagged` sets read in earlier rounds, which
the journal records, and a match is the stale-set error of R-260. `.checked` is released only once every scope added
before it and every file not pending is typed; a scope added at it or later opens the next round, and the loop ends its
rounds when one adds no scope, or fails past the executable's `round_limit`, R-260. The compiler also waits for the loop
before writing the executable, so an error a handler reports through the last `.checked` fails the build. One
executable's stream never waits on another's. The step budget of R-080 counts per message. The loop's subscription,
R-260, filters the stream before the reorder buffer, so a loop subscribed to the default kinds consumes no
`.declaration` and a body edit that creates an instance leaves its journal untouched.

| action              | allowed in              | effect                                                              |
| :------------------ | :---------------------- | :------------------------------------------------------------------ |
| read typed trees    | any message             | salsa reads, recorded as the loop's dependencies                    |
| `build.report`      | any message             | a `meta.Diagnostic`, R-245; an error fails the build                |
| `build.write_data`  | any, carried out after  | an `.ns` text file, R-408, under `out/gen/`, never an input of any build |
| `build.request_run` | any, carried out after  | a `Builder` request, R-078, never in the language server            |
| `build.copy_file`   | any, carried out after  | a `Builder` request, R-078, never in the language server; a target outside `out/` needs the `.write` grant, R-307 |
| `build.add_scope`   | any message             | a constructed scope, R-243; at `.checked` or later, a new round     |

Files under `out/` are never program inputs, and no request may write a file the build reads as source or through
`file.embed`, R-105, so a loop cannot write source and read it back. That closes the route around R-074.

### Recording for reuse

The loop is a salsa query, `build_loop(program) -> BuildJournal`. Its dependencies are exactly the messages it consumed
and the trees it read. The journal lists each action with the index of the message that caused it, a generated scope
included with its stable hash and its round, so a replay adds the same scope at the same point. On the next
revision the driver finds the first consumed message or read whose hash changed, replays the journal's actions before
that point and resumes the interpreter from the checkpoint before it. Each journal entry records the steps its handler
call charged, which the replay charges again, R-080, and the journal lists every `meta.tagged` set the loop read
with its round, for the stale-set check. A body edit that the loop never read leaves the
journal untouched, so R-016's 8 ms path never runs the loop; under hot reload the loop runs off the patch path and its
errors are reported without undoing the patch, R-260.

The interpreter's arena, frames included, is checkpointed copy-on-write every 1024 messages and at each `.checked`, so a
resume never re-runs more than 1024 messages of handler code.

The language server runs the same loop on save, never per keystroke, to its last `.checked`, then `.complete`, never
`.linked`, R-081, and shows its diagnostics: once the loop ends it publishes each open file's diagnostics at the
file's current version, changed or not, so a client and a test see when the save's work is done; between saves it
shows the last journal's. Writes and run requests stay in the journal and are never carried out.

The simulated build drives the loop with a seeded message stream from a generated program and asserts three
properties: release order equals canonical order under every job order and every round count up to the limit; a
journal replay equals a fresh run; and an iteration after `.complete` ends the loop instead of blocking. A fourth, from
P5: a handler adding a generated scope in answer to a late file's message leaves its importer pending, never hung,
under 100 schedule seeds.

## Backends, linking and targets

| backend           | builds                                         | grain                   | output                               |
| :---------------- | :--------------------------------------------- | :---------------------- | :----------------------------------- |
| LLVM, per file    | `debug`, `dev` ahead of time; `release` until P10 | the functions and instances of one file that the program reaches per module | objects, cached per function hash |
| TPDE, per file    | `debug` ahead of time on Linux, once its trial passes, R-294 | as LLVM, per file | objects, cached per function hash |
| LLVM, ORC         | `debug`, `dev` under `nya run` and `nya watch` | a file's uncompiled functions per first call, a revision's patches per module | ORC-linked code in the program |
| LLVM, units       | `release`, `bench`, `profile`                  | codegen units, 2 per core | objects, ThinLTO summaries |
| LLVM, units       | `test`, `fuzz` at `-O1`, `coverage` at `-O0`   | codegen units, 2 per core | objects, no ThinLTO        |
| SPIR-V            | `@shader` entries                              | one entry               | an `rspirv` module                   |

Each build mode fixes its backend and optimization, R-134, R-069, as the table under Build modes, in Toolchain and
build, lists.

- [ ] **R-069** The typed program has one lowering for the CPU, to LLVM IR, in every mode. LLVM compiles it, but for
      `debug` on Linux once TPDE's trial passes, R-294, and is linked into `nya` as a library together with lld, so
      `nya` stays one executable that needs nothing installed. `debug` and `dev`, at `-O0` with fast instruction
      selection and at `-O1`, generate one LLVM module per file ahead of time, of the functions the program reaches,
      R-197, and cache the object code, R-017; under `nya run` on the host a first call compiles every not yet compiled
      function of the called function's file that the program reaches in one module, each hot reload revision's patches
      are one module, usually one function, and both go through LLVM's ORC JIT, R-014, R-018. Every other mode runs its
      pipeline over parallel code generation units, R-134: `release`, `bench` and `profile` join them by ThinLTO, so the
      whole program is optimized without one serial module, and `test`, `fuzz` and `coverage` link them without it, with
      per-function target features for R-232 in every mode. Units come at P10; before it every mode is a module per
      file, and `release` exists from P3 as `-O2` over those modules. The interpreter and every mode lower the same
      layouts, calls and traps, and the differential tests under Fuzzing, in Compiler architecture, hold them to the
      same output. `benches/runtime_release` measures the release result against the same programs written in C and
      built with `clang -O2`, and reports the ratio per program, which may not pass 1.5, R-014, and beside it what frame
      pointers cost the C twin. `nya` pins one exact LLVM point release, LLVM 23.1.7, through `inkwell` 0.11.0 with its
      `llvm23-1` features, Dependencies, over `llvm-sys` 231.0.6, and upgrades it at most once a year on a dated
      decision, never to follow LLVM's cadence. LLVM, clang and lld are built once per host triple in a separate pinned
      job, cached by version and patch hash, with only the LLVM targets R-012 needs, X86, AArch64, RISCV and
      WebAssembly, and `nya` links that archive, so nobody rebuilds LLVM to build `nya`; the `nya` binary's size has a
      budget in `benches/budgets.toml`, first 200 MB, set from the first build. `crates/backend` calls LLVM and clang
      only through the safe facade of `crates/nya_native`, whose header is the one file an upgrade edits, which wraps
      `inkwell`'s `unsafe` calls, `llvm_sys::orc2` for the LLJIT, and C++ shims for what neither offers: ORC's
      out-of-process executor control, the `SimpleRemoteEPC` session, `MemoryAccess` writes and calls into the executor,
      and `lldMain`; inkwell's DIBuilder and `llvm_sys::orc2`'s objects, resource trackers, lookups and absolute symbols
      cover the rest. LLVM IR stays the one lowering for the CPU through v1, and SPIR-V is the shader backend, R-090.
      ORC runs with one `TargetMachine` per worker thread, the small PIC code model, so FastISel never falls back for
      the code model, and a reserved address range for JIT code and the call table; LLJIT is built with no compile
      threads of its own, so every thread the compiler runs is the `Executor`'s. ThinLTO on ELF and COFF goes through
      `fatlto-pre-link<O2;thinlto;emit-summary>` and lld's `--fat-lto-objects`, C API only; `wasm64` release links its
      units without ThinLTO until a measured need, since the embedded-bitcode pass refuses wasm.

LLVM is linked statically into the shipped binary, `inkwell`'s `llvm23-1-force-static` over the pinned archive;
development against a shared LLVM uses `llvm23-1-prefer-dynamic`. The archive's 709 static constructors run at every
start, about 1 ms; targets, TargetMachines and LLJIT are created on the first codegen request, so `nya check`,
`nya format`, `nya doc` and `nya lsp` never initialize them, spawn `llvm-jitlink-executor` or the macro host before a
native macro is used, or decode an `out/` cache, which they map. A one-file `nya check` reaches its first diagnostic in
under 2 ms of CPU, a target in `benches/budgets.toml`. There is no dlopen'd `libnya_llvm.so`. Measured 2026-12-22:
0.86 ms to the first diagnostic of the 3 602-line overview without LLVM, 3.4 ms to `main` with libLLVM.so, 68% of it
the dynamic loader's relocations, which a static link removes; initializing 4 targets and a TargetMachine 0.1 ms
(design repo: `experiments/bench-io/REPORT.md` 1).

Each module gets its TargetMachine's data layout before lowering, or loads take the default layout's alignments.
`riscv64` is RV64GC, features `+m,+a,+f,+d,+c`, with the `lp64d` ABI, set on the TargetMachine and as the module flag
`target-abi`; the `generic` CPU alone is soft-float RV64I. LLVM, clang and lld 23.1.7 build objects for every triple of
R-012. The target table, `TARGETS` in `crates/backend/src/codegen_llvm.rs`, holds one row per pair but the three of
`none`, P5's: its name, its triple, `<arch>-unknown-linux-gnu`, `<arch>-unknown-linux-android`, `<arch>-w64-windows-gnu`
or `wasm64-unknown-unknown`, its object format and lld driver, the directory of its shipped archives,
`<arch>-linux-glibc` on Linux and the pair's name elsewhere, how a system library is written on the command line and the
flags that collect unreached sections. A build leaves its objects at `out/cache/<module>.o`, and one for a row other
than the host's at `out/cache/<target>/<module>.o`. The linker reads them under names of that build alone, opened by 16
random hex digits, and they are renamed onto their places after it, so builds of one project at once, of two modes, two
root files or two texts, never read each other's. A link that fails, as a check that fails, leaves `out/bin/` as it was.

Ahead of time, a debug or dev job lowers the function instances of one file that the program reaches, R-197, into one
LLVM module, whose nya IR `nya build -compiler_dump codegen` prints, where `nya check` prints every function, and runs
`-O0` with fast instruction selection, or `-O1`, and in `debug` on Linux TPDE once its trial passes, R-294. LLVM selects
by FastISel on `x86_64`, `aarch64` and `wasm64`, by SelectionDAG on `riscv64` and by GlobalISel nowhere, over IR shaped
for FastISel with its fallbacks counted, R-294, below. The object is rebuilt only when a function's IR hash changed,
R-017, so a million lines make about as many objects and DWARF units as files, not functions. A file over 100 function
instances splits into modules of at most 100, in symbol order, so one huge file cannot cost hundreds of ms per edit. An
instance of a generic declaration is emitted in the module of the function that reaches it first in the walk from the
program's roots, R-197, so a function the program does not reach moves no code between modules; an instance under 64 IR
instructions of a `std` declaration is emitted `linkonce_odr` into every module that calls it, so the std forms inline
before ThinLTO exists. Measured 2026-12-22 over 2M uses each at `-O2` (design repo: `experiments/mini-d/`): with every
`language/core` instance in `language/core`'s own module, std `?` cost 5.7 ns against 1.3 ns for its hand-written
`switch`, `!` 9.9 against 5.3 ns and `for` 0.9 ns over `loop`, since no module could inline `Option._?`, and in the
interpreter 19.2, 19.7 and 35 steps more per use; the instances are small, `Range.next` 50 IR instructions, `Result._!`
43, `Option._?` 37, `Result.or` 35, `Option.or` 31. Compile time cost is small either way: per use, std `?` lowers to 16
fewer IR instructions and checks 0.8 us faster than the hand-written switch, std `for` 5 more and 1.6 us slower than
`loop`, and an expansion copies about 13 nodes. One job makes a module and compiles it, so no LLVM IR outlives a
module's part, The memory system; how a unit of `release` reaches ThinLTO is decided at P10, never as bitcode in `debug`
or `dev`. Ahead of time builds hand the objects to lld in symbol order. Under `nya run` the code goes to LLVM's ORC JIT,
whose executor runs in the program's process, ORC's out-of-process execution: `std/hot`, with LLVM's `OrcTargetProcess`
mapping and relocating until P10, so the code runs in the program, not in the compiler. Each function carries its debug
info from `DIBuilder`.

Measured 2026-12-22 on 6 000 generated functions, 98 929 lines at 4.9 LLVM instructions per line, with DWARF (design
repo: `experiments/bench-pipeline/REPORT.md` 1 and 4, `notes/2026-12-22-spikes/llvm.md`): LLVM, emission and `-O0`
codegen, is 97% of debug build CPU, 1.16 us per LLVM instruction, 154k lines/s per core; our lowering runs at 12.5M
lines/s; a bitcode hand-off adds 60% to codegen; one module per function costs 3 times the codegen, 4.2 times cold at
10k functions, and 15 times the relink, about 90 us of fixed setup per module. A body edit in a 165k-line program
recompiles its file's module in 9 ms and relinks 100 objects in 6.7 ms; a first-call storm of 10 000 one-function
modules would take about 1 s on one thread, hence a file per first call. Projected at 1M lines on 8 cores: about 0.85 s
of LLVM and 60 ms of link, just inside R-014's 1 s, the risk being LLVM instructions per line.

Every other mode gives LLVM one `inkwell::context::Context` per codegen unit and thread. Units are call-graph clusters
sized to about equal IR. In `release`, `bench` and `profile` the `-O2` pipeline runs per unit, then ThinLTO joins them,
so no single serial module exists; `test` and `fuzz` run `-O1` and `coverage` `-O0` per unit, with no ThinLTO, R-134.

Parallel codegen units joined by ThinLTO are decided, R-069, as rustc's codegen units do; the new part is a call-graph
partitioner, and the gain is release builds that scale with cores. `release` exists from P3 as `-O2` over the per-file
modules, with no ThinLTO, so P3's and P9's gates measure an optimized build; P10 adds the units and ThinLTO, Plan.

Until the units join, `release` inlines across files by copies. Each module that names a small function, in a call or in
a constant, takes a copy of it, `linkonce_odr`, which LLVM drops once nothing calls it: a function of `std` or
`language` under 64 nya IR instructions, any other of at most 32, generic or not, its trap blocks not counted, and what
the copies name in turn. A function no other module names is `internal`, so LLVM drops the unreached, inlines what is
called once and passes no argument nothing reads; every other one is external. Both are read from the program's nya IR
before any module is written, so the objects are byte-identical at any thread count, and a module's key in the cache of
R-017 holds the hashes of its copies in every mode, and in `release` and `dev` its functions' linkages. Modules without
an entry among them are a part of a program, whose functions all stay external. `debug` and `dev` copy the `std`
instances above and nothing else, a definition of one `linkonce_odr` too. In `dev` a function no other module names is
`internal` as well, since `-O1` inlines within a file, and an external function is compiled once more after its last
call is gone; an edit that begins or ends the calls of a function from other files changes the object of its file. The
other functions of `debug`, and those of `dev` under ORC, are external, since the functions other files call would else
change a file's object, and ORC finds a function by its name. So is, in every mode, a function that something outside
the nya IR names, a `@c_export` function from P8 on. An `internal` function that stands keeps its name in the
executable's symbols. A copy lies in the section of
its module's other functions, in no group of its own: the linker binds the name to one copy, and the bytes of the others
stay in the executable.

Every mode keeps frame pointers, `release` too: each nya function carries LLVM's `"frame-pointer"="all"`, leaf functions
among them, which states no fact LLVM could exploit, R-348, and the C sources of a program, R-013, and the shipped
archives, R-404, are compiled with `-fno-omit-frame-pointer` and `-mno-omit-leaf-frame-pointer`, without which clang
drops a leaf's frame on `aarch64`. So the stack walk of R-242, and the one `nya crash` makes over the stacks of a
capture, R-208, follow one chain of frames in every build, through C too, with no unwind table. On `windows` the walk
reads the unwind tables, which the platform requires, and on `wasm64-web` the report holds the engine's stack, R-208.
The cost is a register and a few instructions per call, and it is measured: from P3 on `benches/runtime_release` builds
each program's C twin a second time with both flags and reports the ratio of the two twins beside nya's own.

- [ ] **R-294** The LLVM lowering emits only what fast instruction selection handles: register-sized scalars and
      pointers as values, aggregates through memory, booleans as `i8` in memory and `i1` only in branches, and no
      intrinsic outside a list FastISel supports. `debug` and the ORC path select FastISel and never GlobalISel, on
      every architecture LLVM has FastISel for, `x86_64`, `aarch64` and `wasm64`, and SelectionDAG on `riscv64`. The
      backend counts FastISel fallbacks from `-fast-isel-report-on-fallback` diagnostics through the context's handler,
      since release LLVM has no statistics, and a nonzero count in `debug` is a performance bug with a test, but for the
      shapes listed below, which FastISel refuses as clang's ABI or the cheapest lowering writes them: each is counted
      apart by its shape and reported, and any other stays a bug at zero. A conversion between a float and an integer of
      32 bits or fewer is no such shape: it is a bug until the lowering runs it at a wider signed integer. The facade
      sets FastISel on and GlobalISel off on each `-O0` TargetMachine, since AArch64 defaults to GlobalISel at `-O0`.
      x86_64 FastISel lowers only SysV arguments, so on `x86_64-windows` every function's argument lowering falls back;
      that count is reported apart and is not a bug. Every module runs with LLVM's library function recognition off, nya
      never emits a transcendental intrinsic, and `std/math`'s functions keep stable symbols that collide with no `libm`
      name, so LLVM never folds a float call with the build host's `libm`, R-042. On Linux, `x86_64` and `aarch64`,
      TPDE's LLVM-IR backend compiles `debug` ahead of time behind the same `function_code` query, consuming the same
      IR, so one lowering stays, and LLVM `-O0` takes each module TPDE refuses. It becomes the default once its trial
      shows that it builds against the pinned LLVM, gives lines and variables to a debugger, and compiles faster; until
      then LLVM `-O0` compiles every `debug` build. The trial of 2026-12-31 failed on the second, below.

A `b1` value is an `i8` holding 0 or 1, and an `i1` lives only between a compare or an overflow flag and its branch or
its byte, combined with others on the way by `and`, `or`, `xor` and `select` where a conversion or a range has two ends;
a `b1` read from memory keeps its low bit. A branch or a check that reads a compare of its own block is written the
compare once more, a check of integers its opposite, since FastISel makes one compare and one jump of the pair and drops
the byte nothing else reads; a check of floats reads the byte, whose opposite is true for a NaN. The code after a check
stands right behind it, so a check that passes jumps nowhere, and a check that a constant divisor or count cannot fail
is not written. A nya prototype takes and returns an 8- or 16-bit class as `i32`, widened by
its sign at the call or the return and truncated on the other side, since FastISel lowers no narrower parameter on
`x86_64` and no narrower result on `aarch64`. On `aarch64`, whose FastISel takes the overflow intrinsics and divisions
at `i32` and `i64` alone, and on `wasm64`, narrow checked arithmetic and division run at `i32`, a result that truncation
changes being the overflow. `wasm64`'s FastISel selects no arithmetic under 32 bits and no intrinsic, so there the
facade runs every narrower scalar operation at `i32` and traps by the instruction `unreachable` as inline assembly,
which no pass removes as it may LLVM's own `unreachable`, and the backend checks overflow by plain arithmetic and a
compare, a product by its high half from the products of its halves, and copies memory at `-O0` by loads and stores of
its words, in a loop past 16 of them. The code is not position-independent, that mode being dynamic linking's there
and reaching each address through imported globals. A shift's count is masked to the width after its trap check, since
`aarch64`'s FastISel takes no constant count at or past the width, even in a block no run reaches.
`every_scalar_row_selects_through_fastisel_without_a_fallback` runs every row over every class of 64 bits or fewer it
takes, the rows and `f16` listed below apart, through `llc`, with no fallback on any of the three architectures but that
of a call through a function value on `aarch64`,
`every_float_conversion_falls_back_only_where_the_spec_says` holds each conversion to the table below,
`scalar_float_rows_fall_back_on_the_listed_instructions_alone` holds every scalar float and conversion row to the exact
list of the instructions each architecture refuses, and `generated_ir_falls_back_only_on_the_listed_shapes` holds
generated IR to the shapes listed.

Two shapes of integer code still fall back, measured 2026-12-23 with the devenv's `llc` 23.1.7 at `-O0`: a function on
`x86_64` whose integer and pointer parameters, the context and the result address among them, pass six, and one on
`aarch64` whose pass eight, for its argument lowering; every row over a 128-bit class, its parameters, results, loads,
stores, arithmetic and compares, the branch on such a compare and a jump passing one to a block, on every architecture.
R-294 counts both apart.

The rows of P3, P5 and P9 add eight shapes that count apart too, measured the same way, `wasm64` with nya's own
features:

- A vector's rows and the branch on its lanes' mask, on every architecture. `x86_64` alone selects some, over 128 bits:
  a load, a store, a wrapping add, a wrapping subtract, a bitwise operator, float arithmetic and a wrapping multiply of
  16-bit lanes; another multiply, a compare and every other width measured fall back there too.
- Every row over an `f16`, a move included, on every architecture.
- The fused multiply-add: on `aarch64` the call of `llvm.fma`; the other two compute it in the module's own function on
  128 bits, whose rows fall back as above.
- The ordered `!=` of two `f64`, on `wasm64` alone.
- Atomics. On `x86_64` every one and `fence`. On `aarch64` every load, `fence`, an `atomic_rmw` and a compare exchange
  of 8 or 16 bits and a compare exchange of a `ptr`; every store and the others of 32 and 64 bits are selected. On
  `wasm64` every compare exchange, which LLVM writes there as a load, a compare and a store: the `insertvalue`s that
  build its pair and, of an 8- or 16-bit one, the `extractvalue` that takes the value found out of it. There too an 8-
  or 16-bit `atomic_rmw` that adds, subtracts or is bitwise; with the `atomics` feature, which nya does not set yet,
  every atomic and `fence`.
- Every `call_value` on `aarch64`, whose environment is a `nest` argument, R-053; it counts apart.
- A `call_value` whose callee LLVM folds to an offset from a global, on `wasm64` alone; generated IR writes one, no
  program does.
- A conversion between an `f32` or `f64` and a number, by the class of that number. Of those the table names only the
  ones with a `u64` and the ones between `f32` and `f64` count apart; one with an integer of 32 bits or fewer falls back
  as it is lowered now and stays a bug, R-294, since a wider signed integer, `s32` or `s64`, is selected:

| architecture | float to integer falls back | integer to float falls back | between `f32` and `f64` |
|---|---|---|---|
| `x86_64` | `s8`, `s16`, `u8`, `u16`, `u32`, `u64` | `s8`, `s16`, `u8`, `u16`, `u32`, `u64` | selected |
| `aarch64` | `s8`, `s16`, `u8`, `u16` | none | selected |
| `wasm64` | `s8`, `s16`, `u8`, `u16`, `u32`, `u64` | `s8`, `s16`, `u8`, `u16`, `u32`, `u64` | falls back |

Every conversion of 64 bits or fewer the table leaves out is selected: `s32` and `s64` on `x86_64` and `wasm64`, a float
to a 32- or 64-bit integer on `aarch64`.

A value crossing to or from C has the LLVM type clang gives it, R-303, which the lowering cannot choose, so these count
apart as well. Measured the same way, `c_values_fall_back_only_where_the_spec_says` holding the list:

- On `x86_64` a struct passed or returned as a vector, `struct { f32, f32 }` as `<2 x float>`; a `byval` argument over
  32 bytes; and in the wrapper C calls a nya function through, a result in two registers and a `byval` or `sret`
  parameter.
- On `aarch64` a struct passed as an array, `[2 x i64]` or `[2 x float]`; a result written to an address, `sret`; every
  variadic call; and in the wrapper an array parameter, a result in two registers and an `sret` parameter.
- On `wasm64` a `byval` argument, every variadic call, and in the wrapper a `byval` parameter.

The codegen stage counts, once per build and zero included, `codegen.functions`, the functions it emits, C's `main`, the
wrappers C calls nya through, the trap handler and its copies of other modules' functions included, `codegen.copies`,
those copies alone, `codegen.fastisel_fallbacks`, the fallbacks of R-294 that are performance bugs, and
`codegen.fastisel_fallbacks_apart`, those reported apart, Windows' argument lowering, the `musttail` blocks of tail
calls, each call through a function value on `aarch64` and the other shapes listed above. Beside its row's dump, it
prints `-compiler_dump llvm`: one `dump` event per LLVM module it hands to LLVM's pass manager or to ORC, before any
pass runs, `nya build` and `nya run` alike, but none for the trap handler's own module, which lowers no file and is the
same for every program of a target, carrying `file`, the source file the module lowers, `target`, the target row as
`-target` names it, `fast_isel` and `global_isel`, the instruction selection set on that module's TargetMachine,
`level`, the optimization level the build's mode runs the module's passes at, 0, 1 or 2, and `text`, the module's LLVM
IR, so a backend test reads the emitted shape of R-294, R-315 and R-348 through `cli::run`, at every level and for the
modules `nya run` hands ORC in `debug` and `dev`.

`-compiler_dump llvm_passes` shows the same modules function by function, on both sides of the passes `level` runs: one
`dump` event per function a module defines on either side, in the module's order and then those a pass made, with the
fields of `llvm` but `text`, and `symbol`, `before` and `after`, the function's LLVM IR as it is handed to LLVM and once
the passes ran, before the code generator, where `clang -S -emit-llvm` shows C; `before` is null for a function a pass
made and `after` for one the passes removed. `-O0` runs no pass, so there both are the same. Under `-format short` an
event of either dump is a comment line naming its file and machine and then the IR over its own lines, as LLVM writes
it, the one exception to R-336's line per event. Both dumps are the same bytes at every thread count, and asking for
them changes no object. Under `nya run` and `nya watch` they show what ORC gets, so a test reads from a function's own
event that its calls go through the slots of R-019.

No mode emits `noalias`, `nocapture` or another unaliased-pointer parameter attribute on a nya function; the one
aliasing fact the backend states is R-087's scoped `!alias.scope` and `!noalias` metadata among a call's checked
arguments, where that check is compiled in. A test of the backend asserts that no emitted module carries the attribute
on a nya function, and the P10 differential compares `-O2` with the metadata against `-O2` without it.

- [ ] **R-348** The backend adds no illegal behaviour of its own. It emits only the LLVM attributes and metadata whose
      violation is already on the language's closed list of illegal behaviour, R-325: `nonnull` on `*T`, R-254,
      alignment, and R-087's scoped alias metadata; `"frame-pointer"`, Backends, linking and targets, states no fact and
      is none of them. It emits no `noundef` and no `range` on a load, a load of a `b8`, enum or tag from C, `meta.cast`
      or disk included, no `!nonnull` on a load from C memory, and no `nsw`, `nuw`, `exact` or `inbounds` unless a nya
      check of that fact precedes it in the same block, so `-O2` has no poison to exploit that `-O0` hides. A check
      `checks = .off` removes, R-121, is gone, never an assumption: no `llvm.assume` and no `unreachable` on its failure
      path. A backend test scans every module the backend hands to LLVM's pass manager, at every optimization level,
      before any pass runs, for each of these, `inbounds` and `nuw` on GEPs included, as it scans for `noalias`,
      skipping intrinsic declarations, since `llvm.memcpy` carries `noalias` by LLVM's contract; flags LLVM's passes
      derive are out of scope, as `default<O2>` soundly infers `inbounds`, `nuw` and `noundef`. A nya `copy` never
      overlaps except the exact self-copy LangRef allows. It passes from P6. The facade never calls inkwell's
      `build_struct_gep` or `build_in_bounds_gep`, which emit `getelementptr inbounds nuw`; it lowers field addresses
      with `build_gep` and constant indices.

Three shapes hold before any pass, so that backend tests read them from `-compiler_dump llvm`. A copy of an aggregate of
64 bytes or more is a call of `llvm.memcpy`, R-305, but on `wasm64` as stated above. LLVM's `freeze`, R-277, stands in
the function that reads or in the index operator of the library which that function calls. LLVM's parameters are the
context and then the arguments in the order of the signature, so those of a `Slice(*mut T)` stand at its place, R-087.

A `tail` call, and a self call R-390 makes one without the word, lowers to an LLVM `musttail` call followed by `ret`;
the function's input, which the interpreter reads too, records which self calls qualify, found in its checked body, so
the decision is the function's own and needs no call graph. Every other call is emitted `notail` and every definition
carries `disable-tail-calls`, which turns `tailcallelim` off in the `-O2` pipeline and leaves `musttail` alone, so LLVM
never drops a frame the crash report needs, R-208; a module test finds no `tail` marker on an ordinary call at `-O2`.
Caller and callee have equal parameter and return types, R-390, so they share one LLVM prototype, context first, R-315,
and the default convention; no `tailcc` and no thunk exist. Under `nya run` a call through the call table of R-016 is an
indirect `musttail` of the same convention. `x86_64` and `aarch64` take every case, and `wasm64` sets the `tail-call`
feature on each TargetMachine and emits `return_call`, which every browser with 64-bit memory ships, R-285. With equal
prototypes the incoming argument area fits the outgoing arguments on every target. An aggregate argument is the address
of bytes the callee owns: a `call` or `call_value` copies the aggregate to a slot of the caller's frame and passes that,
but passes the slot the aggregate lies in when it is the result of a `load`, `call` or `call_value` of the same block
and no other operand of the function names it, so nothing else reads those bytes and a loop fills them again before it
calls again. A `tail_call` writes each new aggregate over its own parameter's bytes, which lie in the frame of the last
ordinary caller, and passes the address on. It copies each parameter it passes at another position to a temporary first,
and only then writes. No nya call emits `byval`; a C call does where clang says so, R-303. So a `musttail` LLVM refuses
is a compiler bug, reported through the crash funnel, never a diagnostic. FastISel hands each `musttail` block to
SelectionDAG, and on `aarch64` each call through a function value, whose environment is a `nest` argument, R-053; those
fallbacks are counted apart, as Windows' are, R-294. A test runs a tail cycle of 10^8 calls on a 64 KiB thread stack in
every mode, under ORC and in the interpreter.

The CPU has one lowering through v1, to LLVM IR; SPIR-V is the shader backend. LLVM compiles that IR in every mode and
on every target, but for `debug` on Linux, which TPDE compiles once its trial passes, R-294. TPDE reads the same LLVM
IR, so no `Backend` trait is kept for a Cranelift or hand-written debug backend. Its trial ran on 2026-12-31, ahead of
the memory of R-378 and the parallel checks of R-015, over commit `0f48fc63dad71364ad91c10c6de69cd56e7fc6da` of
`github.com/tpde2/tpde`, and failed, so nothing of TPDE is in the compiler. PROJECT_SPEC, Decisions, has the numbers.

| question | answer |
| :------- | :----- |
| does it build against LLVM 23.1.7 | yes, unchanged; 23.1 is the version its authors name first |
| does it write debug information | no: neither lines nor variables, and it reads none of what the IR holds |
| how is a module it refuses told apart | by trying: its call returns false. The trap records, by their block addresses and `!associated`, have it refuse 446 of 1,036 modules, which hold 94% of the instructions; without them it refuses 2 |
| can ORC load what it writes | yes, on `x86_64` |
| is it faster | not shown for the IR as nya writes it, most of which it refuses; with the addresses of the trap records removed, 9 to 16 times LLVM `-O0` in code generation, and its programs run as fast |

A new trial waits for a TPDE that writes debug information. Its pull request 41, "Add support for debug line info", open
since 2026-05-15, writes lines and no variables. A new trial then needs trap records that TPDE accepts too, on `aarch64`
without `udf` as inline assembly. TPDE is Apache-2.0 with the LLVM exception, its encoders `fadec` and `disarm` are
under the BSD licence of three clauses, and all join Dependencies, pinned by commit and hash, once a trial passes.
`benches/compile_cold` runs from week 5, P1a's first week, so the trend is visible long before P4.

lld is linked in through the facade's C++ shim in `crates/nya_native`, built by `build.rs` with the `cc` crate, calling
`lld::lldMain` for ELF, COFF and, through lld's wasm linker, WebAssembly, R-011, R-285. For `none`, the memory layout
`build.nl` states, R-181, becomes the linker script `crates/backend/src/link.rs` hands lld. clang is linked the same way
for C sources, R-013, and classifies every C signature through `CodeGenABITypes`, a shim of `crates/nya_native` that
`crates/backend/src/c_import.rs` calls, R-303, so nya keeps no per-target ABI tables of its own. lld keeps global state,
so the facade serializes its calls with one lock; in process it links 100 objects in 0.5 to 1 ms where an `ld.lld`
subprocess takes 6 to 13 ms. Until R-011 lands, P8, the toolchain links with the system `cc`, the call in `link.rs`
marked as the temporary `system_cc_link` of Development. Debug builds never relink on the edit path, R-016. The whole
program compiles at once, so the compiler knows every function, every piece of data and every relocation before it
writes a byte.

Containers, imports and shipped headers per os are the table under Targets and linking, in Toolchain and build. The
`web` os is the target `wasm64-web`, R-285. Each reaches the kernel through its own platform module:

| os      | talks to the kernel through                 |
| :------ | :------------------------------------------ |
| linux   | system calls from `std/os/linux`            |
| windows | the Win32 API                               |
| android | bionic and the NDK's stable APIs            |
| none    | `std/mmio` and `asm`, R-180, R-181          |
| web     | `std/os/web`'s JavaScript imports, R-285    |

The architectures are `x86_64`, `aarch64`, `riscv64` and `riscv32`, R-012, and `wasm64`, R-285. LLVM covers more; a
target is a row of the table below and its tests. `std` carries one platform module per os, chosen at compile time by
the target constant, so cross compiling needs no sysroot. The shipped headers and stubs, musl, glibc's headers and
symbol database, mingw-w64, bionic's headers, the NDK's library stubs and compiler-rt's source, R-305, each with its
`SOURCE`, R-302, sit under the toolchain repository's `vendor/`, R-011, R-013, beside the sources of the shipped C
libraries, R-403, whose archives `cargo xtask archives` builds, R-404. `link.rs` resolves an `@c_import`'s library to
`build.nl`'s own archives first and a shipped one second, and hands lld the shipped archives in the order their
`SOURCE`s state.

**One description of a target.** `target.rs` of `crates/nya_native`, which the harness gives every crate, holds one row
for each pair of R-012, and everything else asks it for what it holds: the size of a pointer, the alignment of 8 bytes,
whether C's `char` is unsigned, the widths of its `long` and `long double`, LLVM's triple, features and ABI, the
relocation mode, the widest atomic access, how it links, and from which phase it is checked and built. The type of a
count and the largest type follow from the size of a pointer. The row stands beside `lib/` in what a program's database
is made with and never changes there, so the checker, the interpreter, the lowering and the queries read the same one,
R-080, and no query records that it did; the code generator, the linker and `nya bind` read the row of their own target.
What one tool alone takes stands in that tool, as clang's names of processors in `bind.rs`. LLVM's data layout is not
written down a second time: a test reads it from LLVM for each row and holds the row to it. The rule `pointer_sizes` of
`cargo xtask style` finds a pointer's size written as a number outside that file: a constant named for it, or the arm of
a `match` that gives it for the variant `Pointer`.

The targets with 32-bit pointers, each a row, its features and its tests. `riscv32-none` comes first and its code
generation next; the others follow in this order when the designer asks for one:

| target         | LLVM triple                     | what it takes beside the row                                                  |
| :------------- | :------------------------------ | :---------------------------------------------------------------------------- |
| `riscv32-none` | `riscv32-unknown-none-elf`      | atomic operations without instructions for them, R-202, and QEMU's `virt`     |
| `x86-linux`    | `i686-unknown-linux-gnu`        | 8 bytes aligned to 4, musl for `i386`, `std/os/linux`'s calls; runs natively  |
| `arm-linux`    | `armv7-unknown-linux-gnueabihf` | musl for `armhf`, `std/os/linux`'s calls and `qemu-user`                      |
| `thumb-none`   | `thumbv7m-none-eabi`            | Cortex-M's vector table, R-181, and QEMU's `mps2-an385`                       |
| `wasm32-web`   | `wasm32-unknown-unknown`        | the glue of `wasm64-web` with 32-bit addresses, for browsers without memory64 |

The shipped archives lie in `archives/<directory>/<name>/` of the toolchain, the directory the target table's,
`<arch>-linux-glibc` on Linux and the pair's name elsewhere: `lib<name>.a`; `link`, a line `archive <name>` or `system
<name>` for each of what follows it on the link line, in order; and `licences.txt`. The directory is the one
`NYA_ARCHIVES` names, else `../archives` beside the `nya` executable, else the checkout's `target/archives`, which
`cargo xtask archives` writes. The driver installs the names it finds there in the database, since a query reads no
file, and the checker refuses an `@c_import` of any other name but `c`. A link takes the libraries the entry reaches and
no others, after the objects, each before what it needs, with unreached sections collected. Until lld arrives the same
archives go to `system_cc_link`.

### The SPIR-V backend

A shader is a function with the `@shader` mark. The GPU backend lowers to SPIR-V, which needs structured control flow
with a merge block per selection and loop, and the language has nothing else: no goto, every call direct. It lowers nya
IR beside the table of regions the lowering kept of the checked tree, never the CFG alone, so no structurizer is
written: a multi-level `break`, a `?` and an early `return` become a flag variable and a chain of conditional breaks,
R-090. Shader code counts in `u32`, R-091, and the SPIR-V it emits is the fixed subset of R-094. Shaders lose what R-091
lists: recursion, registry callbacks, `@c_import`, pointers except to bound resources, and allocation. Bound resources
are parameters with `@gpu` marks. The backend emits `OpName` and `OpMemberName` for every type, field and variable it
knows, so naga's WGSL keeps nya's names instead of `type_3` and `global_1`.

Sets and bindings are SDL's, R-406, as `SDL_gpu.h` states them at `SDL_CreateGPUShader` and
`SDL_CreateGPUComputePipeline`; in one set the kinds follow each other in the order listed, their bindings consecutive:

| stage    | SPIR-V set | holds, in order                                                         |
|----------|------------|-------------------------------------------------------------------------|
| vertex   | 0          | sampled textures, storage textures, storage buffers                     |
| vertex   | 1          | uniform buffers                                                         |
| fragment | 2          | sampled textures, storage textures, storage buffers                     |
| fragment | 3          | uniform buffers                                                         |
| compute  | 0          | sampled textures, read-only storage textures, read-only storage buffers |
| compute  | 1          | read-write storage textures, read-write storage buffers                 |
| compute  | 2          | uniform buffers                                                         |

A sampled texture is one combined image sampler. A read-only storage texture is declared as a sampled image and read by
`OpImageFetch`, since SDL binds it as one. A read-write one is an `OpTypeImage` with `Sampled` 2 and the image format of
its mark, `Rgba16f` for `.rgba16_float`, R-092; `R32G32_FLOAT`, which SDL guarantees too, is not offered, since it needs
the `StorageImageExtendedFormats` capability. A storage buffer is a `BufferBlock` struct in the `Uniform` storage class,
SPIR-V 1.0's form, since the `StorageBuffer` class needs an extension SDL does not enable, and it is `NonWritable`
wherever the entry only reads it. The error buffer of R-091 is the last binding of compute's set 1, `gpu.TRAP_SIZE`
bytes whose layout only the backend, which writes them, and `gpu.trap_read`, which decodes them, know: eight `u32`, how
many invocations trapped, then of the first the trap kind, the index of its check in `gpu.trap_sites`, the three lanes
of its invocation id, and of a bounds check the index and the length. An atomic add on the count picks the first. WGSL
has no combined image sampler, so the module handed to naga holds each pair as a texture and a sampler; SDL has no
WebGPU backend, so that module's bindings are bound by no SDL.

`@gpu.vertex_index` and `@gpu.instance_index`, R-090, are `u32` variables of the `Input` storage class decorated
`BuiltIn VertexIndex` and `BuiltIn InstanceIndex`, which need no capability beyond `Shader`. naga turns them into
`vertex_index` and `instance_index`. They are no vertex attribute, take no location and stand in none of R-096's counts.

The reads of R-092 lower so. `sample` is `OpImageSampleImplicitLod` and `sample_level` `OpImageSampleExplicitLod` with
the `Lod` operand, both on the combined image sampler. `load` is `OpImageFetch` with `Lod`, on a sampled texture after
`OpImage` takes the image out of the pair, and `OpImageRead` without `Lod` on a read-write one. Each gives four
components, of which the backend keeps the texel type's lanes. `gather` is `OpImageGather` of component 0, `store`
`OpImageWrite`, and `size` the two size queries below. The `bounds` check before a `load` or `store` compares `level`
with `OpImageQueryLevels` and then `at` with `OpImageQuerySizeLod`, or `at` with `OpImageQuerySize` on a read-write
texture, which needs the `ImageQuery` capability, R-094, declared only in a module with one of these queries. `gpu.ddx`,
`gpu.ddy`, `gpu.fwidth` and `gpu.discard` are `OpDPdx`, `OpDPdy`, `OpFwidth` and `OpKill`, which need no capability
beyond `Shader`.

The atomics of R-092 are `OpAtomicIAdd`, `OpAtomicUMax` or `OpAtomicSMax`, `OpAtomicUMin` or `OpAtomicSMin`,
`OpAtomicExchange` and `OpAtomicCompareExchange`, the last kept from naga, which would make it the weak form, all
relaxed, of `Device` scope on a storage buffer and `Workgroup` scope on shared memory, a variable of the `Workgroup`
storage class. In an entry that uses one on an array, each plain read and write of that array is an atomic one too,
since WGSL asks for it. Both barriers are an `OpControlBarrier` of `Workgroup` scope, with `AcquireRelease` over
workgroup memory and over uniform memory. `@gpu.local_invocation` is `BuiltIn LocalInvocationId`. None needs a
capability beyond `Shader`; each enters the subset with R-094's three tests, the compare exchange without naga's.

A shader's GPU run is compared with its CPU run within the bounds the Vulkan specification's "Precision and Operation of
SPIR-V Instructions" gives a conforming device, R-090, copied here per operation, for 32-bit floats:

| SPIR-V instruction, and the nya operation lowering to it               | bound                                                    |
|------------------------------------------------------------------------|----------------------------------------------------------|
| `OpFAdd`, `OpFSub`, `OpFMul`, `OpFConvert`: `+`, `-`, `*`, conversions | correctly rounded                                        |
| `OpFDiv`: `/`                                                          | 2.5 ULP for a divisor of magnitude in 2^-126 to 2^126    |
| `Fma`                                                                  | inherited from `OpFMul` then `OpFAdd`                    |
| `InverseSqrt`                                                          | 2 ULP                                                    |
| `Sqrt`: `math.sqrt`                                                    | inherited from `1.0 / InverseSqrt(x)`                    |
| `Exp`, `Exp2`                                                          | 3 + 2 * \|x\| ULP                                        |
| `Log`, `Log2`                                                          | 3 ULP outside 0.5 to 2.0, absolute error 2^-21 inside it |
| `Pow`                                                                  | inherited from `Exp2(y * Log2(x))`                       |
| `Sin`, `Cos`: `math.sin`, `math.cos`                                   | absolute error 2^-11 over -pi to pi                      |
| `Tan`: `math.tan`                                                      | inherited from `Sin(x) / Cos(x)`                         |
| `Dot`, `Length`, `Normalize`, `Cross`                                  | inherited from the instructions they are written in      |
| `Asin`, `Acos`: `math.asin`, `math.acos`                       | inherited from `Atan2(x, Sqrt(1.0 - x * x))`, `Atan2(Sqrt(1.0 - x * x), x)` |
| `Atan`, `Atan2`: `math.atan`, `math.atan2`                     | 4096 ULP                                                   |
| `Sinh`, `Cosh`: `math.sinh`, `math.cosh`                       | inherited from `(Exp(x) - Exp(-x)) * 0.5`, `(Exp(x) + Exp(-x)) * 0.5` |
| `Tanh`: `math.tanh`                                            | inherited from `Sinh(x) / Cosh(x)`                         |
| `FAbs`, `Floor`, `Ceil`, `Trunc`, `RoundEven`                  | correctly rounded                                          |

An operation `std/math` writes in nya over these instructions takes the bound they give. Every row is held to its bound,
`+`, `-` and `*` too, R-090, and none to the CPU's bits. Vulkan does not say which neighbour of the exact result a
correctly rounded one is where a shader requests no rounding mode, so either passes. It lets a device flush, so a
subnormal operand or result of any row may count as zero. No operation is `NoContraction`, so Vulkan also lets a device
fuse a product with the sum it goes into and rearrange float operations by the laws of exact arithmetic, `a + b - a`
giving `b`. The table therefore bounds an operation and no expression of several: the comparisons take each operation
alone, its operands read from a buffer and its result stored to one, and `std/math`'s bodies for a shader measure no
rounding error, which such a device computes as zero. The golden document has no device, so `tests/shaders.rs` holds
them.

`sample` and `sample_level` are compared under a linear sampler clamped to the edge, the reads the CPU run makes, R-095.
A device snaps the place between two texels to a step of 2^-`subTexelPrecisionBits` of the way from one to the next, a
limit Vulkan lets be 4 bits and desktop devices give as 8, so for each axis mixed, two for `gpu.Texture2D` and three for
`gpu.Texture3D`, a result may differ by that share of the range the texels span, and beside it by what the conversion of
the texels' format loses, nothing for a format of 32-bit floats. The test reads the limit from the device. `gather`
mixes nothing: at a place further than that step from where its four texels change it is exact but for the format's
conversion.

SPIR-V is the one format the compiler writes, R-094. Vulkan takes it as it is on `linux`, `windows` and `android`, and
`gpu.wgsl` translates it for the browser through the `naga` crate, reached from `std/gpu` as a compiler intrinsic. Users
install nothing. SPIRV-Cross is no output path: the shader tests read every emitted module back with its command, as a
second reader beside `spirv-val`. The resource counts SDL_GPU wants come from the typed program, R-096.

```
@shader fn -> GPU backend -> SPIR-V -> Vulkan
                                    -> naga -> WGSL -> WebGPU, `wasm64-web`
```

The backend's input is a `codegen_spirv::Shader`: the nya IR of the entry and all it reaches, and for each function a
table of regions, one 20-byte row of kind, first block, end, merge block and next-iteration block, which the lowering
writes as it opens each `if`, `switch`, `loop`, labelled block and `defer`. The IR says what is computed, one semantics
for both back ends, and the regions say what the tree knew, so no structurizer finds them again, R-090. A region is one
SPIR-V construct with one merge block; an exit SPIR-V has no branch for sets a flag and leaves the nearest region that
may be left, whose merge block tests it.

- Memory. Logical addressing has no pointer a value may hold, so the backend follows each `ptr` of the IR to the
  variable, resource, field or element it names, and compiles a function once for each resource its parameters are
  bound to. An index the IR widens to `u64` stays the `u32` it was. A layout a buffer holds states at least its first
  field, one repeated by its size being an array. An integer of 8 or 16 bits is computed in 32 and brought back after
  each row that may leave its range; a buffer holds none, SDL enabling no feature for it.
- Arithmetic. No float operation is `NoContraction`, so a device may fuse a product with its sum and rearrange sums,
  R-090; the position a vertex entry returns is `Invariant`, R-095, on its output variable alone. `divide_wrap`
  and `remainder_wrap` are what `/`, `%`, `math.div_truncate` and its siblings lower to in the copy of a function an
  entry reaches, R-095, as `+` lowers to `add_wrap`. A checked row is written as the test the CPU makes, without the
  test where the operands' types or constants show it holds, so a remainder by a constant is no construct.
- Three lanes, R-092. LLVM's store to a field whose fourth lane's bytes hold another field writes three lanes, which the
  IR's field row tells, and any other zeroes the fourth, R-045. SPIR-V's store never writes a fourth lane, so what lies
  behind an `f32x3` in a buffer a shader writes stays what the program put there.
- Half floats, R-092. An `f16` lane is read from a vertex attribute as an `f32`, which is what SPIR-V without the
  `Float16` capability gives, and any row that computes in `f16` is refused.
- Lines, R-378. In `debug` and `dev` each instruction with a site has an `OpLine` naming its file, line and column, so a
  frame debugger names the nya line; `release` writes none. The bytes of `gpu.spirv` have none in any mode, since they
  are a query's answer, R-381, until each function names a source of its own in the module, `docs/TODO.md`, Open work.
  `-compiler_dump spirv` prints the module as disassembly, one `dump` event a line carrying `shader`, the entry, `index`
  and `text`.
- Forms. `Form::Combined` is what SDL binds and `gpu.spirv` gives; `Form::Separate`, a texture beside its sampler, is
  what naga translates. In it an exit's test is a selection of its own, since naga 31.0.1 takes a `switch` case that
  ends in a branch leaving on both sides for one that falls through, and a dead division by a constant zero divides by
  1, since naga refuses the constant.

`tests/backend/codegen_spirv.rs` and its directory hold the backend without the frontend: every module, generated ones
among them, through `spirv-val --target-env vulkan1.0`, SPIRV-Cross and naga, and generated compute entries dispatched
through SDL's GPU API on lavapipe with Vulkan's validation layer on, SDL's `offscreen` video driver opening no window,
each result equal to the same IR through LLVM, since their floats are small whole numbers, which every device computes
exactly, and each trap reported where that run traps. There too the functions of `std/gpu` run against their CPU half,
the reads of a texture as said above and the derivatives not at all, and every field of a std140 and a std430 struct
travels both ways, R-092, R-095.

## Hot reload (compiler side)

The running debug or dev program holds a small agent compiled in from `std/hot`, reachable over a local socket, or on
Android over a TCP port `adb forward` maps, R-287; it is ORC's executor in the program. `nya watch` rebuilds the
functions an edit touched with LLVM at the mode's level, `-O0` in `debug` and `-O1` in `dev`, with every inliner of a
changed callee in `dev`, R-016; ORC links each into the program through the agent, and the agent swaps the table
entries, R-018, R-019. The program never stops longer than the swap. Changed constants are patched the same way.

`std/hot`'s nya side exists from P4: `hot.safe_point()`, the slot table swap of R-019 and the token check of R-353,
the functions `safe_point`, `slots_swap` and `token_check` of `lib/std/hot.nl`, each defined there in nya with its body.
Until it has `Result` and system calls, P6 and P8, ORC's memory mapping and relocation in the program are LLVM's own
`OrcTargetProcess`, linked into `debug` and `dev` programs on the host through `crates/nya_native` as a temporary C++
executor, the temporary `orc_target_process` of Development. `std/hot` takes them over at P10, gated by a protocol
differential: one patch sequence through both executors gives one memory image.

Stable names make this possible, R-025. There is no raw function pointer to go stale: a run time function value is a
named function, a literal without captures, R-263, or a `c_fn` of a `@c_export` function, R-053, R-201. A type whose
layout changed is the one thing patching cannot do safely, so `main` reruns in the same process with the context kept,
R-029. The only state outside
parameters is the context, R-200, so what survives a reload is exactly what the program holds in its own state.

1. Under `nya run` and `nya watch`, from P4, every call of a debug or dev build is an indirect call through
   `__nya_call_table[index]`, the lazy table of R-014 and the patch table of R-019; every other build calls directly.
   The index comes from
   `out/cache/symbols.index`, an append-only map from stable symbol to slot, so slots survive recompiles.
2. At start every slot points at a resolver stub. The first call asks the compiler over the agent socket for that
   function, R-014; the compiler compiles it and ORC's JITLink links it into the program's memory.
3. On a save, `notify` reports the file's directory, each source directory watched non-recursively, since a watch on
   the file itself ends at the first rename save, and `notify-debouncer-full` with a 1 ms window folds an editor's 4 to
   8 events into one change in about 1.3 ms; batches arriving during a revision join the next one. Where inotify is
   unavailable or its watch limit is reached, the watcher stats the loaded files every second and says so. Salsa
   recomputes, and only changed `function_code` results produce a
   `Patch { revision, slot, code, relocations, data }`. A function the edit deleted gets a patch to a stub that traps
   with kind `hole`, naming its symbol and the revision that removed it, R-352.
4. ORC's executor maps fresh pages read-write, copies, applies relocations against the call table and the data table,
   then maps them read-execute. Windows uses `VirtualProtect`;
   `aarch64` flushes the instruction cache and `riscv64` runs `fence.i` on every hart that may run the code.
5. Once every running thread has reached `hot.safe_point()`, the main loop between frames, each worker between jobs and
   a thread of `thread.start` in its own loop, the agent swaps every pending slot with release stores, all patches of
   one revision at once; pending revisions coalesce, so only the newest is applied. A function value stored in data is a
   slot index, so it follows the swap, R-019. A changed signature patches the function and every caller in one revision,
   since a caller's old code calling the new slot passes the old arguments; if the safe point's frame-pointer walk, 6,
   finds a return address inside a caller's old code, the revision is not applied and `main` reruns with the context
   kept, R-029, the event naming the caller.
6. Old code is freed once a frame-pointer walk of every thread at a later safe point finds no return address inside it,
   R-019. Every build keeps frame pointers, Backends, linking and targets.
7. A changed layout used by live data reruns `main` with the context kept, carrying `context.state` over field by field,
   R-029: a field is carried only when its type's layout fingerprint, and that of every type it reaches by pointer,
   slice or `std` container, is unchanged; otherwise its `migrate` hook rebuilds it or the reload fails. Changed
   constants are patched through the data table; an old revision's constant data stays mapped for the session, since a
   `String` or `Slice` in `context.state` may still point into it.
8. A changed `@shader` entry changes the constant its `gpu.spirv` call made, with its translation. The constant is
   patched as any other, and the program, which reads the new SPIR-V at its next safe point, recreates the pipeline,
   R-097.

The executable on disk is rewritten afterwards, off the path to the running program, R-016. The budget is R-016's:
rebuilt in under 8 ms, ending when the changed function's object, compiled alone as its revision's ORC module, is handed
to the agent, and pending in the agent under 10 ms from the save's first inotify event; the swap waits for the next safe
point, and `benches/hot_reload` reports all three. A `watch` event of R-336 carries `kind`, one of `pending`, `applied`,
`rejected`, `rerun` and `held`, R-018, `revision`, the revision's number, `symbols`, each patched or held symbol as
`{symbol, file, line}`, its stable symbol, R-025, the source file and the 1-based line of its declaration, R-352,
`time_ms`, `rebuild_ms`, `caller` and `threads`; a `held` event's `threads` is the index of each thread that has not
reached a safe point, in start order from the main thread at 0, and it is written once the patch has waited 1000 ms,
R-019. The three times are fields of those events, in milliseconds with microsecond precision: the `pending` event's
`rebuild_ms`, from the debounced change to the ORC hand-off, and `time_ms`, from the save's first inotify event, and the
`applied` event's `time_ms`, the wait for the safe point. The agent's socket is `out/hot/agent.socket` and its token
`out/hot/agent.token` beside it, both mode 0600, R-353. The agent's link logs the `socket_refused` of R-353 when it
closes a connection that presented no token, `hot.link_closed` with the revision then pending, `hot.reconnected` when
`nya watch` opens it again, and `hot.applied` with the revision a safe point swapped in. Ahead of time objects stay per
file module, R-069; code per function exists only on the ORC path. A thread that never reaches a safe point holds the
patch pending, and `nya watch` names it after one second.

Measured 2026-12-22 in process through the C API (design repo: `notes/2026-12-22-spikes/llvm.md`,
`experiments/bench-io/REPORT.md` 4): edit to swapped 153 to 166 us in process and 332 to 388 us with an out-of-process
executor, of it compiling one function 121 to 170 us; LLJIT creation 0.5 ms, 1.5 ms out of process. Save to raw inotify
event 0.03 to 0.28 ms; a 20 ms debounce window alone would take twice R-016's 10 ms. The call table is the redirection:
the C API has lazy reexports but cannot repoint a resolved stub, so ORC's own laziness is not used. Measured 2026-12-22
on three tiny compilers at about 110k lines (design repo: `notes/2026-12-22-tiny-compilers/COMPARE.md`): edit to
swapped without a watcher 1.4 to 4.5 ms, one function compiled in 0.4 to 1.0 ms, ORC-linked in 80 to 133 us, swapped
in under 1 us; through the watcher 2.8 to 11 ms, quiet windows of 2 to 10 ms taking 70 to 90% of it; a rebuild that
relinks the executable 16 to 22.5 ms, a relink growing with the objects; compiling a whole program's 6 241 functions
at start, serially, 1.18 s, hence a session start lazy per file, budgeted as hot session start under Compile speed.

- [ ] **R-352** The compiler side of R-018's revisions, whose events and messages LANGUAGE_SPEC.md states: every save
  that checks starts a numbered revision, and the session keeps the revision running and the revision of the source;
  each event carries the patched symbols with file and line and the milliseconds taken or waited, in the `watch` event's
  fields, R-336; a `held` event is written once the patch has waited 1000 ms and names the held threads. A deleted
  function's slot is pointed at a generated stub that traps with kind `hole`; an old revision's constant data stays
  mapped for the session; pending revisions coalesce into one patch at the safe point. Crash reports and trace frames
  under `nya watch` carry the revision, and `nya crash` reads that revision's debug info, which ORC registers per
  revision. P4: one fixture per rule of R-018 and of this requirement in the simulated session suite, but crash reports,
  trace frames and `nya crash`, which land at P10 with R-208 and R-242, their fixture tagged P10. The event is
  `{"nya":1,"event":"watch","kind":"applied","revision":15,"symbols":[...],"time_ms":3.0,"rebuild_ms":null,"caller":null,"threads":null}`,
  its fields those of R-336, each symbol an object of `symbol`, `file` and `line`, and the human line of R-336 renders
  from it; fixtures compare the JSON.
- [ ] **R-353** The agent's socket is owner-only: a Unix socket under `out/` with mode 0600, on Windows a named pipe
      with an owner-only ACL, and on Android a port bound to localhost on the device that `adb forward` maps. Every
      connection presents a random token `nya watch` writes beside the socket with the same permissions; a connection
      without it is closed and logged: a `warn` event `socket_refused` of the session's log, its arguments the socket, 0
      the agent's and 1 the warm database's, and the count of bytes presented, the agent reporting its refusals to `nya
      watch` over its authenticated link. The same authenticated channel is the control socket of a program that `nya
      watch` runs, which so has one; any other program may open its own, LANGUAGE_SPEC, R-436. `nya watch` removes its
      socket and token on every exit, and replaces stale ones at its start. The warm database socket of R-351 follows
      the same rule, and `nya mcp` speaks stdio only. P4, with `nya watch`; the simulated agent link injects a
      connection without the token.

ORC's TargetMachines, R-069, are reused across compilations. JIT
objects are registered with GDB and LLDB through the JIT interface once per object, and a revision's patches are one
object, so registration is one batch per revision, never one per function, since GDB rewalks its whole list per
registration; `LLVMOrcLLJITEnableDebugSupport` works in and out of process, debug info adding about 50 us per compile,
and `perf` gets a jitdump file. `nya debug` is the debugger for JIT builds; Windows debuggers read only PDBs, for which
no JIT registration exists.

Hot reload is specified per target, R-287: ORC patching on every os but `none` and `web`, that is Linux, Windows and
Android; on `none` and `wasm64-web` `nya watch` rebuilds and restarts carrying the context, and on `wasm64-web` that
restart may reinstantiate the module against the page's memory, which is the restart of R-018.

`none` and `wasm64-web` allow no writable-then-executable memory, so there `nya watch` builds ahead of time and, on
each save, restarts the program through its runner, R-287. At the last `hot.safe_point()` before the restart `std/hot`
writes `context.state` out through reflection over the runner's channel, QEMU's serial port or the page's WebSocket
to `nya`, and the new run reads it back field by field, R-029.

## Debugging and debug info

Debugging is reading the program's own description. The compiler already holds every scope, local and type, R-160, so a
debug build keeps where each local lives, R-162, and the hot reload agent that patches functions also stops them,
R-163. A breakpoint is one more patch, a probe is a breakpoint that prints the scope and continues, and a trap prints
the scope by itself, R-164. With every effect at the platform modules, a recorded run replays exactly, so a bug seen
once is a file that reproduces it, R-165. `nya debug` serves the Debug Adapter Protocol,
`crates/backend/src/debug_adapter.rs`, sets breakpoints and probes on the running program through the agent and replays
a recorded run, R-163, R-165. On `none` it speaks to QEMU's gdb stub and on `wasm64-web` to the browser's debugging
protocol instead, R-287.

- Variable locations come from LLVM's `DIBuilder` in every mode, written as DWARF on Linux and Android, as DWARF
  in the ELF on `none`, as DWARF in custom sections on `wasm64-web`, and as CodeView in a PDB on Windows, through lld;
  `release` and `bench` write them to the separate debug file of R-208, R-162.
- Every tag of a type, of a field and of a union's variant, R-073, goes into the debug info beside its declaration, the
  tag type's stable symbol and the value's constant bytes, with no tag known to the compiler; `nya crash` and `nya
  debug` read `std/text`'s `#secret` there, R-208.
- `meta.locals()` at run time is built from the same location tables, without allocating, R-161.
- Hot reloaded functions are announced through the GDB JIT interface, one object per patch revision, and a jitdump
  file, R-259, so `perf`, gdb and lldb name patched code; each patch emits its function's DWARF and registers it
  there. Every function ORC links on Windows registers its unwind table through `RtlAddFunctionTable`, so the stack
  trace of R-242 walks through patched frames. On Windows `nya debug`, R-163, is the debugger for patched code; the RAD
  Debugger and Visual Studio, which
  do not read the GDB JIT interface, see the executable on disk only.
- A trap of any `meta.TrapKind` reaches the crash handler with the stack trace of R-242, R-121; after a sound one
  `std`'s handler in a debug or dev build prints each frame's locals by reading the capture of R-208 against the
  location tables, R-164, and `nya crash` renders every build's from the report.
- Expanded code maps back through the span origin table, R-273: prelude glue collapses to the line of its use, so a
  step never enters `language/core`, operand code keeps the user's lines, and a user macro is an inlined frame through
  `DILocation.inlinedAt`. `@debug_info(.collapse)` or `@debug_info(.inline)` on a declaration picks.

## LSP and the tool surface

`nya lsp` holds one `Database` per program, a program being what `nya check` loads for an open file. One program answers
for every open file of its project that it holds, and a file that stands alone for itself only, whichever program
imports it, R-442. The main thread alone applies edits to them. Requests run as jobs on database clones. An edit bumps
the revision, and running queries unwind with `salsa::Cancelled`, which the request turns into a `ContentModified`
error. `$/cancelRequest` cancels one request through its clone's `cancellation_token()`, found in the server's own map
from `RequestId` to token, since `lsp-server` tracks no cancellation. Measured 2026-12-22 through
`Connection::memory()`: a hover round trip 12.7 us median, `ContentModified` 0.01 to 0.15 ms after an edit,
`RequestCanceled` 0.10 to 0.14 ms after a cancel (design repo: `notes/2026-12-22-spikes/tooling.md`). Every request runs
under `catch_unwind` and reports through the crash funnel instead of dying.

Diagnostics for open files run at priority zero, the rest of the program at priority one. An open file's own errors may
be published first and those that need the whole program after them, both for one version of the document; the revision
is settled at the second publish. One more check may follow these, the settled check, below. Compile time code runs with
the same budgets as in a build, so a runaway constant is a diagnostic, never a hung editor, and `Builder` requests are
never carried out, R-081. Tests drive the server through `lsp_server::Connection::memory()`, in process, with no stdio.

The settled check. `CheckRound` counts the checks of one program over one version of its inputs. The last to end asks
`Database::may_follow_order`, after it asked the files that another program publishes, too, where scopes under arguments
lead to others, since `nya check` counts those as well. Where the answer is yes, one background job after another checks
the program's files in their order in a new database, `Loaded::unasked`, the path that `nya check` takes after a circle,
so it gives the same by construction. A file is published again only where its diagnostics differ. The two databases
share the texts, the first is let go once the second holds them, and the second is dropped at its last file. There is
one settled check for a version of the inputs, and one more only where the program takes over a file of another that
closed: an edit of the program cancels it, an edit of another program does not, and no request begins, ends or delays
it. Requests read the first database: until the settled check has ended and after it, a hover may say that a value of a
circle is in error or has none where the published diagnostic says the other, and a code action offers the fixes of the
diagnostics that the first check found. An open document whose program an edit left as it was has its last diagnostics
sent again and is not checked again, so no older answer follows a settled one.

`catch_unwind` does not catch a signal, so native macros, R-274, never run in the server's process, and in a project the
user has not trusted, R-081, they do not run at all, the interpreter expanding them instead: one child, `nya` started as
a macro host, runs them over a pipe and is restarted after a crash, which becomes a diagnostic at the use, R-081. The
server never clones or fetches; a repository missing under `vendor/` is a diagnostic offering `nya build`. Completion
and hover answer at a p99 under 50 ms, and the open file's diagnostics arrive at a p99 under 50 ms after a body edit and
under 200 ms after a summary change, on the 1M-line corpus, R-312; three tiny compilers took 0.1 to 0.9 ms for a body
edit at 110k lines. A generated test replays a seeded edit sequence into the server and compares its diagnostics and the
checked type of every declaration with what `nya check` computes from the same files, from P2. User operators are
highlighted by semantic tokens, never by the tree-sitter grammar, R-007.

Hints, R-437, are read from `declaration_names` of the declarations the asked range meets. Completion and signature help
check a copy of the function around the cursor with the name being written replaced, which writes no revision. The index
of public names, R-438, holds one entry per file of the project, R-442, and of each folder of the toolchain's `lib/`,
made from the file's summary, or from its outline for a file of `std/` or `language/`, by a job at priority one and
again for a file that changed; no file is checked for it. A declaration of `std/` being written without its `;` hides
the one behind it until it has one. A request reads the project's files still missing first, then those of
`lib/std/`, `lib/language/` and `lib/bindings/` before the other folders, up to 256 KiB, or one larger file alone, and
offers at most 100 of what it finds, 20 scopes among them.

The formatter and the server read the tree as written, never an expansion, R-004, R-272; a hover shows the expansion
of the form under the cursor, and `nya query expand -at <file:line:column>` prints it. Completion inside a macro
operand, `timed("x", { player. })`, expands the call once speculatively with a placeholder identifier at the cursor and
completes from the expansion's scopes, at most one expansion per request, cancelled with it, R-255.

Compile time code in the server polls salsa's cancellation every 4096 steps, interpreted or native, and a cancelled
result is never memoized, R-081. The server checks one active target, the one the project's build program states or the
host's, and `nya check` covers the pairs the program lists beside it. What the server knows of a project's settings is
the answer of one query, the build program of the nearest `build.nl` or the default one run in the interpreter as `nya
check` runs it, so an edit to `build.nl` changes them as any edit does and its requests stay data nobody carries out,
R-081.

The commands are R-001's, in the table under One executable; `-compiler_trace <file>` writes the trace of Tracing,
below.

`crates/cli/src/queries.rs` declares each query once: its name, its arguments, the salsa queries it reads and the JSON
shape of its answer. The `nya query` subcommands, `nya eval`, text `nya doc`, the MCP tools of `nya mcp` and the
server's custom requests are generated from that one table, so a query added there exists in all of them.

- [ ] **R-351** `nya query`, `nya eval`, `nya doc` and `nya mcp` answer from the same salsa queries the language server
      uses, generated from one table in `crates/cli`. `nya lsp` and `nya watch` publish their database on a socket under
      `out/database/`, owner-only as R-353 states; `nya query`, `nya check`, `nya test` and `nya mcp` attach to it when
      it exists and run cold otherwise, also where the socket refuses them, saying which in their summary, R-336.
      Attached, a query answers under 50 ms at p99 and `nya check` reports a one-file body edit's diagnostics under 200
      ms from the command's start, on the 1M-line corpus, R-312's numbers; cold, `nya check` reports its time against
      the frontend budget of R-014. `nya test affected` runs the tests whose call graph reaches a function or constant
      whose R-017 hash changed since the last run in this `out/`. `nya eval` runs under the build's budgets and carries
      out no request, R-081. P2 for `type`, `definition`, `references` and `symbols`; P5 for the attached `nya check`;
      P7 for `affected`, with `nya test`.

## The compiler held to the language's principles

The compiler is tested the way nya programs are: deterministic simulation and fuzzing are its main tests, unit and
golden tests stand beside them, and every failure is a seed that replays exactly.

### Deterministic simulation with seeds and faults

Every source of nondeterminism enters through one trait of `crates/harness`, in `sim.rs`, or `jobs.rs` for threads, and
`.clippy.toml` forbids the direct call anywhere else. Its lists: `disallowed-methods` `std::fs::read`,
`std::fs::read_to_string`, `std::fs::write`, `std::fs::read_dir`, `std::fs::metadata`, `std::fs::symlink_metadata`,
`std::fs::create_dir`, `std::fs::create_dir_all`, `std::fs::remove_file`, `std::fs::remove_dir`,
`std::fs::remove_dir_all`, `std::fs::rename`, `std::fs::copy`, `std::fs::canonicalize`, `std::fs::read_link`,
`std::fs::hard_link`, `std::fs::set_permissions` and `std::fs::exists`, `std::time::Instant::now`,
`std::time::Instant::elapsed`, `std::time::SystemTime::now`, `std::time::SystemTime::elapsed`, `std::thread::spawn`,
`std::thread::Builder::spawn`, `std::thread::scope`, `std::thread::sleep`, `std::process::Command::new`,
`std::env::var`, `std::env::vars`, `std::env::args`, `std::env::current_exe`, `std::env::current_dir`,
`std::env::temp_dir`, the last three behind `Environment`, `std::io::stdout`, `std::io::stderr`, `memmap2::Mmap::map`
and `notify::recommended_watcher`; `disallowed-types` `std::fs::File`, `std::fs::OpenOptions`, `std::fs::DirBuilder`,
`std::collections::HashMap` and `std::collections::HashSet` with their `RandomState`, so `FxHashMap` passes until the
refactor of R-378 has replaced the last one; `disallowed-macros` `println`, `eprintln`, `print`, `eprint` and `dbg`.
Clippy matches no glob, so each path is listed, and week 1 plants a call of each entry to test the list.
`clippy::iter_over_hash_type` is denied in `[workspace.lints]`, so no output depends on a hash map's order. Exempt are
`sim.rs` and `jobs.rs` of `crates/harness`, each by one file-level `#![allow]`, `xtask/`, by its own `xtask/clippy.toml`
without the lists, each `build.rs`, by the same `#![allow]`, and `benches/compile_frontend_ir.rs` and
`benches/hot_reload_ir.rs`, whose gungraun `main!` expands `std::env::args` and `eprintln!`, each by one of
`disallowed-methods` and `disallowed-macros`; `cargo xtask structure` fails such an `#![allow]` anywhere else:
everything else that touches files, tests, benches, the crash funnel, the trace and log writers and the fuzz mutator and
reducer included, goes through `harness::sim::RealFileSystem`, so the list has no other exemption. `getrandom` is used
only in `sim.rs`.

| source           | trait                    | real implementation         | simulated implementation                      |
| :--------------- | :----------------------- | :-------------------------- | :-------------------------------------------- |
| files            | `FileSystem`             | `std::fs`, `notify` watcher debounced 1 ms, polling fallback; `map_read_only(path)` for `out/cache/`, `memmap2` | in-memory `BTreeMap`, each file and name synced or not; seeded latency and faults; `map_read_only` returns the stored bytes |
| time             | `Clock`                  | `Instant`                   | virtual nanoseconds advanced by the scheduler, 1 us a job |
| threads          | `Executor`               | `ThreadExecutor`            | `SimulatedExecutor`, seeded ready queue       |
| editor           | `lsp_server::Connection` | stdio                       | a seeded script of edits and requests         |
| hot reload agent | `AgentLink`              | local socket, TCP over adb  | an in-memory model of the program             |
| debugger client  | the DAP connection       | stdio                       | a seeded script of DAP requests               |
| memory           | `Budget`                 | the counted bytes of the platform's `Memory` | counted, with a ceiling drawn by `Platform::faults` |
| network, git     | `GitRemote`              | `gix` over `rustls`, R-286  | seeded in-memory repositories, tags, commits  |
| processes        | `Processes`              | `std::process::Command`     | scripted exits, output and spawn failures by seed |
| environment      | `Environment`            | `std::env` and the host's thread count | a fixed map and a fixed thread count from the scenario |
| local sockets    | `LocalSocket`            | Unix socket, named pipe, TCP | in-memory pairs; R-351's database, R-353's agent |
| terminal         | `Console`                | stdout, stderr              | captured buffers compared by the test         |
| entropy          | `Entropy`                | `getrandom` of the OS       | drawn from the seed                           |

Every random number is `draw_hash(seed, step, draw)` of `sim.rs`: the output function of splitmix64 over the seed, xored
with the mixed step, plus the draw's share of a fixed odd constant, so step 0 gives splitmix64's own outputs and its
published vectors hold the hash. A step is one read, one scheduled job, one mutated input, and draws count from 0 in
each, so a draw added at the end of a step leaves every other step's draws, and the seeds that failed before, as they
were. `Random` carries the seed, the step and the count of draws and nothing a draw returned. Each source draws from a
stream of its own, `Seed::stream`.

Faults are injected at probe points: every query entry and exit, every read, listing and change of a file, every write
to standard output, every spawn, every job start. Those of the simulated platform are rates of one table, `Faults` of
`sim.rs`, drawn by its one `FaultPoints`, `Platform::faults`. Each kind that fires is kept in order with the path it hit
and logged as `fault.fired`, so a failing seed's log tells its faults. A test opens a window of faults with `rates_set`
and closes it so too, ends the process at a chosen change with `end_schedule`, and starts the next over what is left
with `restart`. A test's own reads and writes of files, outside a trace session, draw nothing; a write to the console
draws always, since a command prints its summary after its session. `MemoryCeiling` is drawn once for each seed and
table of rates, the most units the memory gives, 1,023 at the highest: when a take is refused depends on the bytes held,
and a draw at each take would differ between a real pool's runs. It refuses inside a trace session alone and fires at
each refusal.

| fault                 | injected as                     | expected outcome                                |
| :-------------------- | :------------------------------ | :---------------------------------------------- |
| slow read             | virtual delay of 0 to 500 ms    | same output, later                              |
| failing read          | `EIO` or a short read           | one diagnostic per path with the OS error, R-380, no crash |
| failing listing       | `EIO` of a directory            | the same; a search over a project names the directory it could not list, R-005 |
| cancelled LSP request | a cancel at a seeded probe      | `ContentModified`; the next answer equals fresh |
| edit racing a build   | a `FileSystem` write mid-build  | output equals a fresh build of one revision     |
| worker crash          | a panic in a seeded job         | an internal error, Failure modes 9; other jobs finish |
| evaluation past its memory | R-080's budget hit at a seeded lower ceiling | a budget diagnostic with the call stack |
| memory refused        | the platform's `Budget` refuses a take above its seed's `MemoryCeiling` | an internal error naming the bytes asked for and held, exit 4; in the server the end of that check alone |
| agent loss            | socket closed mid-patch         | program keeps old code, `nya watch` reconnects  |
| unreachable host      | `GitRemote` refuses to connect  | a diagnostic at the import naming the host      |
| missing tag or commit | the remote lacks the `@`'s name | a diagnostic at the import naming the `@`       |
| partial clone         | a fetch cut at a seeded byte    | no half clone kept; the next load clones again  |
| moved tag             | the remote moves a tag's commit | a fresh clone's build fails naming both commits |
| hostile tree          | a hook, symlink or CR path      | checkout refused with a diagnostic, nothing run |
| corrupt cache file    | a flipped byte in a mapped `out/cache/` file | an xxh3 mismatch, a rebuild, output equal to a cold build |
| macro host death      | the host process killed at a seeded step | a diagnostic at the use, the host restarted, R-081 |
| failed spawn          | `Processes` refuses `cc`, a runner or the executor, `EAGAIN` | a diagnostic naming the tool, Failure modes 22 and 33 |
| failed write          | `EIO` before the write, after a first part of its bytes, or `ENOSPC` and no room until a file goes | an error naming the file, exit 3; a source file keeps its old text |
| failed rename         | `EIO`, half of them after the rename took effect | the same, the renames before it undone       |
| failed or lying sync  | `EIO`, or success with nothing synced | the first as a failed write; the second shows only at a power loss |
| save during a run     | someone else's write before a seeded read or write of `nya format`, a chosen one of `nya fix` | the save stands, exit 3 |
| end of the process    | at a seeded or a chosen change of the files, a write it is at torn | every source file whole, as it was or as it was to be; the next run ends the work |
| power loss            | the same, and of what no sync wrote each name old or new, each file empty, cut or whole | the same |
| clock jump            | up to an hour at a read or a change | same output                                     |
| failed output write   | `ENOSPC` at a seeded write to stdout, its bytes lost, later ones written | exit 3 unless the command failed already, said on stderr; a summary written names the process's exit code, R-337 |

A failure prints its seed. `nya-sim -replay <seed>` reruns it exactly, and the trace from the virtual clock is
deterministic too, so two traces diff. A seeded test reads `NYA_SEED=<n>`, else runs its fixed seed budget in either
mode of `NYA_CI`, Development, and judges every seed of it, until 65 failed. A failure tells how many seeds ran, lists
those that failed and, of the first to run, `NYA_SEED=<n> cargo test --test <t> <name>`, the build it failed in,
commit and dirty flag, the last lines of its log and the path of its trace,
`out/crash/tests/<target>-<name>-<seed>.json`. Every trace file names the build and the seed in its `otherData`. A seed
that failed is kept as a row of `KEPT_SEEDS` in `sim.rs`, target, test, seed and what it found, and runs before the
test's range from then on. The `nya` binary takes the hidden flag `-compiler_seed <n>`, which runs the command on the
`SimulatedExecutor` from seed `n` and seeds the fault points from `n`. Without it, a real platform runs on the
`ThreadExecutor` and a simulated one on the `SimulatedExecutor` from the platform's own seed. `-compiler_threads <n>`
sets the `ThreadExecutor`'s worker count, the host's thread count read through `Environment` by default, half as many
each time the system refuses to start them, down to 1 and to 2 in `nya lsp`, `executor.threads_refused` in the trace, 1
running every job on the calling thread and 255 the most, what one trace session records beside the calling thread, and
`-compiler_fault <probe>` panics at that probe for the crash-funnel test. Simulated editor sessions, a seeded sequence
of edits, opens and requests, check every incremental answer against what a fresh database computes from the same files.
One of them runs while reads fail at seeded rates: the window closes, the client says that a file was saved, and from
then on each answer is a fresh database's, so a failed read is never held past the word that the disk changed.

Our own concurrency code, the executor, the reorder buffer and the request queue, uses a `sync` facade. Under
`--cfg shuttle` it maps to the `shuttle` crate, which explores real thread interleavings by seed. The pool's deques are
then `Mutex<VecDeque>` on the facade, since shuttle sees only its own primitives; the worker loop and the pending
counter are the same code, so shuttle checks the pool's protocol and never the deque. `crossbeam-deque` is trusted, its
own loom tests the reference. Executor tests run stub jobs. Salsa's `shuttle` feature routes salsa's own locks through
the same scheduler, so readers on clones run real queries under it from P2. A writer cancelling readers is the honest
limit: `Cancelled` unwinds while a salsa lock is held, shuttle's mutex poisons and salsa's shim panics, 1 of 3 runs of
300 schedules. Until salsa takes the one-line fix ignoring poison, sent upstream, that case is covered by output hashes
across thread counts. A failure prints its `check_random_with_seed` seed and persists its schedule through
`FailurePersistence::File`; PCT runs through `PctScheduler::new_from_seed`, so both replay. Shuttle installs its panic
hook once per process with the first run's `Config`, so `nya-sim` sets it at start. Measured 2026-12-22: 13 us per
schedule, a planted early-done bug found after 29 random schedules (design repo: `notes/2026-12-22-spikes/tooling.md`,
`notes/2026-12-22-spikes/salsa.md`).

### Live invariants

A live invariant is a loose law of the whole running state, held at the quiet points a run already has. Each crate keeps
its laws in const tables of `Law`, `crates/harness/src/invariant.rs`: a name and a check. The platform's `Invariants`
reads a table after each batch of a load, after the lowering of a program that checked, before each report is written or
published, and after each revision and each message of the language server. An `Always` law is broken by one item at one
point. The panic names the law, the point, the seed and the broken items and goes through the crash funnel, after which
the server serves the next message. A `Sometimes` law must hold once in a run, and `laws_met` tells a test which did: a
run without one of them proved little.

A simulated run and a debug build read every item. A release build reads one of 64, from an offset
`draw_hash(seed, point, law)` moves, so the points add up to every item; a broken law is read again whole. The laws of
the memory are read whole in every build, since they cost a byte's read for each 64 KiB unit in use.

| table | its laws |
| :---- | :------- |
| `FrontendState::LAWS` | held trees at most the cap and the files just read; tokens cover the file; nodes, names and types below the ends of their arrays and pools; a file's diagnostics inside it |
| `ServerState::LAWS` | every request answered once, none left when no job runs; every open document held by a program; every check of a program the server holds, none of a later revision |
| `MEMORY_LAWS`, read after a batch, the lowering and a message | every unit taken flagged in a reservation or mapped apart, and none still flagged once it was given back; no free unit where no take looks; no scope of scratch open on the thread that reads |
| `ReportState::LAWS`, `REPORT_LAWS` | every label inside the file it names, on the command line and in the server |

The laws that compare a run with another one, or need the whole run, are held by the suites:

- The incremental answer equals a fresh database built from the same files: diagnostics, hover types, IR hashes,
  constant values.
- A body edit executes no query outside that body's instance and its file's `file_summary` and `declaration_syntax`,
  counted per query kind: `body_check` once, `function_code` once in a session that asks for the hash and never in `nya
  lsp`, `declaration_signature` never, R-381.
- Messages leave the reorder buffer in canonical order, R-260.
- The executable hash is equal across seeds and thread counts.

### Tracing

`crates/harness/src/trace.rs` records spans into per-thread ring buffers of 32-byte events: timestamp, name id, argument
and kind. Every query, job, phase and top-level evaluation is a span. The probe macro that injects faults also opens the
span, so instrumentation costs one call site. `-compiler_trace out/trace.json` writes the Chrome trace format, which
Perfetto loads, and query execution counts come from the same events. A thread keeps its last 1,048,576 events. A trace
of a run with more says how many are gone, `events_lost` in the file and a line on standard error, and holds each
counter's whole total, which begins at the time of the oldest event left with what was lost. The probe is the first
statement of each tracked function's body in `database.rs`, so a memo hit records nothing and the counters of R-381
count executions.

No `tracing` crate is used. Its per-span field handling costs more than the queries it would measure, and the virtual
clock must plug in. The build loop's messages and the trace share stable keys, so a trace event names the message it
produced.

`crates/harness/src/log.rs` is the one logger: leveled, structured events in the same per-thread rings, never a
`println!` or `eprintln!` outside it, which clippy forbids. `-compiler_log <level>` or `NYA_COMPILER_LOG` sets the
level, log events replay under the seed as trace events do, and the crash funnel writes the last ones into the crash
file. Counters, items processed, cache hits, bytes and arena peak, are events too, exported in the trace and by `nya
query compiler-stats`. A log event is a level, a `TraceName` of its static message, its row in the trace's own table of
names, and two `u64` arguments; text beyond that, a path or an OS error, goes to a per-thread byte ring the event points
into, both replaying under the seed. The crash file decodes both through the name table.

- [ ] **R-378** From the first commit, every stage and crate ships with all of these, and a checklist test over
      `crates/` fails CI for a stage lacking one: its data-oriented layout, flat arrays, `u32` ids and no per-node heap
      box, its structures' sizes held by `const` asserts; memory reserved up front, so that the number of its allocator
      calls does not grow with its input, held by a test that builds programs of n and 2n items and compares the calls
      of each owner with its row in `benches/budgets.toml`, where a missing row means 0 and a number only falls; the
      exemptions of The memory system, salsa among them, counted in rows of their own, and what LLVM's arena answers no
      allocator call; work in batches over flat arrays and on every core, no loop over bodies on one thread but the walk
      of Checking on all threads, held by a test that two items of each parallel stage are open at once; hot and cold
      fields in arrays of their own, element sizes chosen for the 64 byte cache line, and SIMD wherever a loop allows
      it, both of these read by the reviewer where no test can hold them; a `divan` bench and a `gungraun`
      instruction-count gate with its budget in `benches/budgets.toml`; unit, property and simulation tests (a
      simulation test runs the stage over the simulated `FileSystem` and `SimulatedExecutor` and asserts one output
      under seeded schedules and faults) and a fuzz target; trace spans at its entry points through the harness probe
      macro; its log events through the harness logger; its counters; and a view of its data through `-compiler_dump
      <stage>` from week 1, in the forms of R-336, one `dump` event per item under `-format json`, and `nya query` from
      P2. A stage is a `[stage.<name>]` row of `benches/budgets.toml` naming its source files, bench, gate, tests, fuzz
      target, probes, log events, counters and dump, and the checklist test checks that each named item exists, runs the
      row's bench input once with tracing on, finds every named probe, log event and counter in the trace and the dump's
      output non-empty, and finds a `const` size assert in each source file that declares a stored array element type, a
      glob of its sources read file by file and one that matches no file failing. A row may be `infrastructure = true`,
      naming its sources, a bench and its tests; the harness, the driver, the generator and the renderer of diagnostics,
      `[stage.render]`, are such rows, and a row's bench is `compile_<file>::<input>`. Every source file under `crates/`
      belongs to at least one row, `syntax.rs` to `lex` and
      `parse`, or the checklist fails; a crate root holding no item but `//!` and module lines belongs to no row, and a
      crate with no row holds no code. P0: the checklist test passes over every crate, the harness, the driver, the
      generator and the renderer as infrastructure rows and each stage hello reaches as a stage row. P0 as well: the
      clauses on memory and batches, for every stage that stands, by the gates of Gates of memory and threads; their
      tests stay open until the refactor's last stage is done, and P0's exit with them.

### Benchmarks and budgets

Stage timings come from the trace spans, summed per stage over the generated corpus at 100 000 lines, one million and
ten million. The corpus is generated by `nya` from `crates/fuzz/src/generate.rs` through a hidden `nya develop corpus
-lines N -seed S`, its statement mix fitted to the ported files from P3, and committed as a generator, never as output.
Its `main` reaches every function of every unit, since a build generates nothing else, R-197, and the speed gates of P4,
R-014, would else measure the generation of a part. `cargo bench` runs `divan` micro benchmarks per stage; CI gates on
instruction counts from `gungraun`, formerly `iai-callgrind`, because they do not drift with machine load. Each needs
its own `main`, so a stage's benches sit in two files, `benches/<name>.rs` with `divan`, reporting time and lines per
second, and `benches/<name>_ir.rs` with `gungraun`, the instruction-count gate; a `[stage]` row's `bench` names the
function of `benches/inputs.rs` that both call, `compile_frontend::lex` naming `inputs::lex`, and the checklist calls it
once with tracing on; a row added in weeks 1 to 4 names `compile_frontend::<row>`, its input `inputs::<row>`, hello's
sources for `load`, `check` and `codegen`. A `[bench]` row is a bench beside the stages, `benches/hot_reload` from P4:
its `bench` `<file>::<input>` names `benches/<file>.rs`, whose `-wall` prints `wall <input> <ns>`, with the bytes read
behind it for a row budgeted per byte, and `benches/<file>_ir.rs`, whose library benchmark `input` in the group `<file>`
counts the bench id `<input>`, as `compile_frontend::lex` names both files of the stages. `cargo xtask bench --check`
walks every `[stage]` and `[bench]` row, counts each row's bench under gungraun, reading the `Ir` of its JSON summary,
and fails a row above its `budgets.toml` `instructions` by more than 10%; `--callgrind-limits` is not the gate. A row
with a budget that gives no count fails too, whatever keeps its bench from one; only a row never counted, its budget 0,
is open while its input reaches a form of a later phase. The benches of a run are counted side by side, as many as cargo
runs jobs, since a count does not depend on load; wall times are taken one after the other. A count is kept in
`target/bench_counts.json` under the hash of the bench's executable, its id, valgrind's version and install path, the
runner, xtask's executable, `lib/std/` and `lib/language/`, which a bench may read while it runs, and any `GUNGRAUN_*`
variable; a run, with `--check` or without, takes a kept count only when that hash is the same, printing `ci: bench <n>
of <m> counts reused`. Every gungraun gate runs its stage on a one-thread `ThreadExecutor`; speedup at 8 threads is a
wall-time clause of `cargo xtask ci full` on the reference machine, never a per-change gate: `--check` times a row
holding `speedup_8` through its bench's `-speedup`, fails a ratio under it, and skips the clause off the reference
machine and against `--budgets`. `gungraun-runner` is pinned to the library's exact version; `cargo xtask bench` builds
it from the lock file into `target/` and puts it first on the benches' `PATH`, so neither CI nor a developer installs
it. Wall time is measured on the reference machine of Development and reported beside the counts, never gated per
change. Measured 2026-12-22 on a box at load 25 to 78: instruction counts repeated within 0.1 to 0.4%, cycles spread up
to 145% (design repo: `notes/2026-12-22-spikes/frontend.md`, `experiments/bench-data/REPORT.md`). The frontend benchmark
reports interning as its own stage, the largest single cost after lexing. Budgets live in `benches/budgets.toml`, and a
regression past 10 percent fails the change.

A row's budget is 0 until its first count writes it. A count more than 10% below its budget lowers the budget to the
count plus 10% in the same change, a ratchet that needs no decision, and only a rise needs one.

Three rows, `query`, `outline` and `check_grown_std`, have `instructions_per_byte` in place of `instructions`. The bench
of `query` asks the names and types of every declaration of `lib/std/` and `lib/language/`, that of `outline` reads the
outline of `language/core`, and that of `check_grown_std` checks a program over a `language/core` of ten times the size,
so their counts grow with the two folders, and their budgets are so many instructions for each byte of them they read,
`check_grown_std`'s for each of the `language/core` it grows from. The bench prints those bytes, the margin of 10% and
the ratchet are those of a total, and a row whose bench prints no bytes, or 0, fails. No program pays for `query`. Every
program pays for the outline, once per load, and `check`, `names` and `load`, which say what a program pays, keep
totals. A comment is as good a byte as any other, so long comments there buy the three rows some room.

### Gates of memory and threads

The memory system and Checking on all threads are held by these gates. Each lands before the code it judges, with
today's numbers, so that no step makes a stage worse in silence.

| gate | it holds | `cargo xtask ci` |
| :--- | :------- | :--------------- |
| scaling | allocator calls per 1,000 added items, for each owner, over eighteen inputs at n and 2n items; a missing row in `benches/budgets.toml` means 0, and a number only falls. The calls that do not grow, `calls_fixed`, are printed and held under a bound, a constant and a constant per worker, set when `batch_run` lands | `fast` |
| stored types | no owned container in a stored type, no stored type without a size assert, no glob that matches nothing, by `cargo xtask structure` | `fast` |
| salsa's fence | no salsa macro outside `database.rs`, and a `cycle_result` on every query that can stand on a cycle, checked over recorded spans and held by tests with two real threads, since the simulated executor has one | `fast` |
| overlap | two items of each parallel stage are open at once, by a meeting point and never a clock | `fast` |
| growth | the counters grow in line with the input, and instructions at most 2.2 times for twice the input | `fast`, instructions `full` |
| reservation | how often each arena and column of The memory system grows in one build: never up to 10,000 lines, at most once below 50,000 and at most twice from there on | `fast`, the largest corpus `full` |
| cache | cycles and last level misses as callgrind models them, beside the instruction counts | `full` |
| ceilings | R-014's three, against C and `clang`, by wall time on the reference machine, each program for itself | `full` |
| the gates | a planted break fails each of the others | `fast` |

The counting allocator wraps `mimalloc` and stands in one test binary alone. It knows the owner by a tag that the query
wrapper sets, so salsa's own calls have a row of their own. LLVM's calls are counted by valgrind's DHAT until its arena
lands and by the arena's counters after that, and clang's over n and 2n distinct C signatures. `calls_fixed` is under a
bound and not ratcheted, since the refactor adds a fixed number of calls by design, a handle and a state for each
worker, and an exact number would refuse the steps that remove the growth.

The ceiling of a `debug` program against C is 2.0 for each program. Its gate is not built yet, `docs/TODO.md`. Once it
is, it holds 13 of the 19 programs at once. The 6 that broke the ceiling on 2026-12-31 are then reported without failing
the gate, each with its measured value in `benches/budgets.toml`, which may only fall, and one that comes under 2.0 is
held there from then on. `debug` was measured at 2.58 in
instructions on 2026-12-24 and at 2.09 on 2026-12-31, and then at 1.57 in run time on a loaded machine, all three
geometric means.

`cargo xtask same --parent` compares a change with the commit before it, in output, exit codes, dumps, objects and
interface files, at 1, 8 and 32 threads. Every step of the refactor passes it. It lands before the first step that needs
it, with three planted changes it must catch. A step that changes what a seed draws lands alone and records the seeds
again in the same commit.

### Fuzzing

| target, `fuzz/fuzz_targets/` | input                         | property                                     |
| :--------------------------- | :---------------------------- | :------------------------------------------- |
| `lex`                        | bytes                         | no panic; the tokens' bytes give the input   |
| `parse`                      | bytes                         | no panic; printing the tree gives the input  |
| `parse_differential`         | generated and mutated source  | hand parser and tree-sitter accept alike     |
| `check`                      | mutated source; generated program structure is not written yet | a diagnostic or success, never panic or hang, a later phase's not supported yet leaving out its declaration alone; every span lies inside the file it names and an edit comes with a help, R-140; from week 4 a success is also lowered, LLVM's verifier accepts every module, and each gives one object, a split one an object per part |
| `query`                      | bytes                         | the queries of R-340 at every place: each span lies in its file, a name's use is among its declaration's references |
| `codegen`                    | generated IR of the opcode table's rows for a row of the target table, both seeded by the input | the IR verifier, LLVM's verifier and code generation accept it, one object per module or per part of a split one, never panic |
| `interpret`                  | generated terminating program | equals the LLVM `-O0` and `-O2` output, NaN and denormal inputs included, by canonical encoding |
| `interpret_body`             | generated checked bodies, seeded by the input | the interpreter ends each call as the generator's model does, in value, trap and steps, within a full and a smaller budget |
| `memory`                     | steps over nested scopes, owned columns and kept answers | each holds what a `Vec` does, answers dropped on another thread among them; at the end no unit is taken |
| `serialize_constant`         | graphs with cycles, interior pointers, padding, every scalar | read-only data round trips, byte-equal across 1 and 8 threads |
| `canonical_encoding`         | a value graph and a relabelled copy | both encode equally, R-289             |
| `memo_identity`              | generated program             | memo on, off and randomly evicted give the same type identities, constant bytes and diagnostics, R-071 |
| `render`                     | a diagnostic's shape, spans and texts over two files | no panic; the terminal form without its colour is the plain one; no form holds a control character or a bidirectional override; the JSON line parses to its event; the short form is one line and one per secondary span; each JSON span's lines, columns and text equal a byte count's, R-140 |
| `language_item` | generated types and literals | each `mirror` of Language items equals its oracle: the hand-written one from the phase the native lands, the interpreted `std` body from P5, R-401 |
| `overload`                   | generated overload sets, by return type too from P6 | the brute-force resolver's answer, a unique fit or an error naming candidates, R-346 |
| `implicit_relations`         | generated type pairs and values | `types.subtype` holding implies `types.converts` holds, and `widen` twice equals `widen` once, the native mirrors from P2, the `std` bodies through the interpreter from P5, R-279, R-401 |
| `build_loop`                 | generated program, job orders | message order equals canonical order         |
| `incremental_edit`           | program plus edit script      | incremental equals fresh                     |
| `language_server`            | a document's text before and after an edit | the session's answers equal a fresh open's, the formatting's edits give `nya format`'s text, never a panic, R-005, R-081 |
| `outline`                    | bytes as a file of `std/`     | its outline and its slices equal its tree    |
| `fold`                       | chains over random group graphs | equals precedence climbing over the graph  |
| `hygiene`                    | templates and callers         | alpha-equivalent under renames in the caller |
| `expand`                     | bytes                         | no panic; the core tree's spans hold, a user's token stands at its origin, every jump has a target or a diagnostic, the core text parses to the core tree, and the reference evaluator runs the body as written and in core forms alike, R-268, R-271, R-273 |
| `expansion`                  | generated program written with the templates | runs as its core `switch` and `loop` expansion does: one exit code, output and trap, R-268, R-271, R-275 |
| `macro_native`               | generated macros, compile time functions, inputs, helper edits | native result equals the interpreter's |
| `cross_target`               | generated terminating program | equal output on every target that runs it    |
| `shader`                     | generated `@shader` entries   | `spirv-val` passes for Vulkan 1.0; SDL's GPU API takes it, R-406; GPU run equals CPU run as R-090 states |
| `cache_load`                 | mutated `out/cache/` files    | rejected or loaded, never a panic or an out-of-bounds read |
| `bind`                       | generated C headers, seeded by the input and cut short by it | two schedules bind to equal files, each `.ni` parses and is formatted, never a panic, R-304 |
| `command_line`               | argument vectors              | a parse or a usage error with exit 2, never a panic, R-178, R-337 |
| `nc_expression`              | generated struct and `.nc` file | `serde.nc_parse` compiled, interpreted and the same declarations compiled as source give equal bits or all refuse, R-411, from P8 |

Each fuzz target is a function over bytes in `crates/fuzz/src/targets.rs`, and `command_line(input, run)` also takes the
function that runs a command line, `cli::run`, since `crates/cli` depends on `crates/fuzz`; `cargo test` on the stable
toolchain runs it over a seeded generator and mutator for a fixed count, which the R-378 checklist runs, and over every
file of `tests/regressions/<name>/`, the inputs that once broke it: a finding is kept by laying its input there under a
name that says what it found. `fuzz/fuzz_targets/<name>.rs` wraps the same function for `cargo fuzz`. A wrapper is added
in the change that gives its target a body, never over an open gate stub, and `cargo xtask fuzz-smoke` runs every
wrapper under `fuzz/fuzz_targets/` with the features it requires, failing a target with a body and no wrapper and a
wrapper whose features are not its body's. `cargo-fuzz` drives them with libFuzzer, from `fuzz/`, the package `nya-fuzz`
outside the workspace, which depends on `crates/fuzz` by path, its bodies reaching the backend or tree-sitter under
`#[cfg(feature = "backend")]` and `#[cfg(feature = "tree_sitter")]`, each such binary's `required-features` naming them,
so a target that reaches no backend builds without LLVM: measured 2026-12-22, 19 s for such a fuzz build (design repo:
`experiments/mini-a/`). `cargo xtask ci full` runs `cargo xtask fuzz-smoke`, every wrapper at once, one process each and
four for each of `check`, `expand` and `query`, which share its seeds, each given 30 s and longer where its seeds alone
take more, counted as one heavy process, so none bitrots, the fate of rust-analyzer's fuzz targets. An input that runs
past the limit of 10 s runs once more when the others have ended, since the limit is wall time on a loaded machine: one
that takes 10 s there too fails, killed at 30 s, and one below that is printed with both times, and its process starts
again for the time it had left, 3 times at most. A wrapper stands for each target with a body. Measured 2026-12-24 on 16
threads of the loaded reference machine: 26 processes for 17 targets took 81 s and 14.0 GiB. Fuzzing uses the pinned
nightly, `nightly-2026-12-19`, 1.103.0, with cargo-fuzz's flags, SanitizerCoverage and AddressSanitizer, and an explicit
`--target` that keeps them out of build scripts, reached only through `cargo xtask fuzz` and `cargo xtask fuzz-smoke`;
everything else builds on the devenv's stable 1.100.1, edition 2024. The parser's input is raw bytes, seeded from
sources, and is to become `arbitrary`'s enum of raw bytes or token-shaped pieces, not written yet, so that most inputs
reach deep parser states. `check`, `query` and `expand` keep one loaded `std/` a process, over which the target has run
once before the first input, and exchange the input's file in it, as the language server does: a panic there runs again
over a program loaded for that input alone, and one that needs the inputs before it is a finding of its own kind, a
fault of the incremental database, whose last 4,096 inputs `cargo xtask fuzz <target> <directory>` replays in one
process. LeakSanitizer looks at these three once, at the process's end, when their program is freed. Measured
2026-12-22: three absent-child bugs found within seconds, then 35k executions/s without ASan, 13k with it.

A grammar-aware generator of well-typed programs from a seed, in the manner of Csmith and YARPGen, grows with each
phase's features. From P1a on, once `crates/fuzz/src/model.rs` evaluates them, not written yet, its programs run three
ways, through the interpreter, the `debug` build and the `release` build, and must agree on output and traps:
differential testing of the executors, judged from P10 by the interpreter's reference mode, R-349. A reducer shrinks the
generator's choice sequence, then the tree, and writes the smallest failing case to `tests/regressions/` with its seed
as a golden test. The interpreter and the lowering are written as separate agent tasks whose brief is the requirement
text, never the other implementation, so one misreading does not give two executors that agree on it.

- [ ] **R-346** Every executor reads the same `CheckedBody`, so the checker is the blind spot of every differential
      above, and it gets oracles that never read it, each kept permanently. The program generator carries its own typed
      model, `crates/fuzz/src/model.rs`: it knows each generated expression's type and computes the expected output and
      trap by evaluating its own tree, extended in each phase to what the generator generates. The model is written
      apart from the interpreter, so each checks the other, and it keeps a typed value model, picking operands that stay
      in range and planting traps at a set rate, so a program runs to its end rather than trapping at its first
      unwrapped add: generators without one trapped in 56% to 98% of programs. For P1a's scalar, struct and loop subset
      it also emits a C twin that clang builds, the devenv's 23.1.7 under the version rule until P3 and `nya`'s own
      from P3, so from week 5, P1a's first week, a generated program has two oracles outside the checker; P1a's gate
      runs 10k seeds of `first_light`-shaped programs through both. The brute-force overload resolver of P2 stays the
      `overload` target's oracle in CI, not only a gate. Beside them stand the hand-written expected output of every
      example, the tree-sitter grammar for the parser, R-007, and the C nyangine per seed, R-191. A new semantic rule
      without an independent oracle names that in its requirement. There is no second checker. There is one brute-force
      resolver, `overload_resolve` in `crates/fuzz/src/overloads.rs`, drawing its sets from `overload_generate`: P2's
      `overload` target holds the two-pass resolver to it, and P6 extends both to return types, R-186, R-282, its gate
      also holding `nya check` and `nya run` over each set's program to its answer. There is one exhaustiveness
      enumerator, `switch_enumerate` in `crates/fuzz/src/oracle.rs`, drawing its switches from `switch_generate`, R-046.
      Every target and test that needs a brute-force overload answer or a coverage verdict takes it from these, never
      from a resolver or an enumerator of its own.

### The test suite

`cargo test` builds and runs every example and compares its output; formats every file and checks nothing changes;
checks that parse, format, parse gives the same tree and that `nya format` is idempotent; and parses every file with the
tree-sitter grammar, `cargo xtask ci` having checked the pinned CLI first. Every diagnostic code has a golden test,
rendered by `nya check` or by the command its `<code>.command` file names, R-145. From P8 on every example builds for
every target and runs through each runner the CI host has, R-012, R-287. From P10 on every shader in the examples runs
on the CPU against expected output, R-095. From P7 on `nya test` runs the language's own test suite written in nya. Each
property and simulation runs in `cargo test` with a fixed seed budget, a property in `cargo xtask ci fast` and `cargo
xtask ci full`, a simulation in `cargo xtask ci full`, in release.

### The crash funnel

One panic hook, which `cli::process_run`, `main`'s one call, installs before anything else, and `catch_unwind` around
every job and request lead to `crates/harness/src/crash.rs`. It writes `out/crash/compiler/<hash>.json`: compiler
version, command, seed, the per-thread query stack the probe macro keeps, input file hashes and the last 4096 trace
events. The input hashes are the xxh3 of the bytes of each file the run read, by path. The hook records a panic on the
thread it happens on, and a job's catch hands that record, its message, location and stacks, to the thread that waits
for the job, which resumes it as the payload, so the report names the job's own panic at any thread count and under any
schedule. The hook waits for the lock of each thread's stack, so jobs that panic together lose none. It records no form
of a later phase, the one allowed panic, which no report names and a check may raise thousands of. Of a map's crashed
jobs the first in item order is reported. The user sees one internal error on stderr with the replay command, Failure
modes 9, and the summary with what the command counted until then. A signal that would end the process, from LLVM, lld
or an overflowed stack, is caught by a handler on an alternate stack in `crates/nya_native`, its C half `signal.c`. The
handler hands the signal's number, and the bytes of memory its thread was refused last, to a thread that has waited
since `main`, and stops its own thread for good, since nothing the signal interrupted can be trusted to unwind. The
waiting thread writes the same report, with the events and open spans of the run, the replay command and the summary,
and ends the process with exit 4 and no exit handler. It asks for each lock 200 ms at most, since the stopped thread
keeps those it held, and leaves out what lies behind one it does not get. A report that takes 30 seconds all the same is
ended by `SIGALRM`, whose handler writes one fixed line and exits 4.

### Data-oriented layout

- Every per-file and per-function structure is a few parallel arrays indexed by `u32`, never a tree of boxes: tokens,
  nodes, checked types, IR instructions.
- Ids are `u32` and interned; strings appear once, in the interner.
- Per-node lists are flat item arrays with a start per node, never `Vec<Vec<_>>` or a small-vector type; a scratch list
  is a `Column` of its scope. There is no `smallvec` or `arrayvec` dependency. Measured 2026-12-22 over 1M nodes: 4
  times fewer instructions and a quarter of the memory of `Vec<Vec<u32>>`, 30% fewer instructions than `SmallVec<[u32;
  4]>`, which is 24 bytes even empty (design repo: `experiments/bench-data/REPORT.md` 6).
- Scratch memory is a scope of the thread's arena, The memory system; nothing frees per node.
- No stage allocates per item, R-378: not per token, node, name, type, function or instruction. The memory system says
  where the memory comes from and what is exempt by name, What the queries keep the form of each answer, and Gates of
  memory and threads how it is held.
- A worker's range of bodies runs on one core, so its arrays stay in that core's cache.
- Work goes in batches of items, Parallelism, and equal lookups are done once: a name, a path, an operator and a
  signature once per distinct key in a body, and an instance's symbol once per build.
- Cached results below the file are position-free, so caches survive inserted lines, R-381.
- Memory budgets per structure are asserted in benchmarks and in the simulated session suite, below.
- Hot and cold fields lie in arrays of their own, element sizes are chosen for the 64 byte cache line, and a loop over a
  flat array uses SIMD wherever it can: five safe functions in `crates/frontend/src/blocks.rs`, written for the compiler
  to vectorize over SSE2, with no choice at run time and no crate for it. It gains at most 2 to 3% of a check, an
  estimate.

## Speed and memory budgets

The spec budgets are the table under Compile speed, in Toolchain and build. Its frontend and warm rows are fixed budgets
and its cold debug row a gate of 1 s, R-014. The ceilings of R-014 against C and `clang` are gates of `cargo xtask ci
full` from the refactor of R-378 on, Gates of memory and threads, that of a `debug` program reported alone, as said
there; the rest are targets. The stage and memory budgets below are targets from P0 and gates from P4, where the speed
phase's measurements on the corpus confirm or raise them by dated decisions. R-085's instance counts are reported from
that phase on. Measured 2026-12-22 on a generated corpus with generics (design repo: `experiments/mini-d/`): 100k lines
made 6 535 instances, 444 of generic declarations, and instantiated `language/core` 9 times in all, since instances
intern by declaration and arguments; 830 122 IR instructions, 765 041 bytecode operations, 7.6 MB of `-O0` objects and a
5.9 MB executable. 1M lines made 65 620 instances, 8.2 M IR instructions, 76 MB of objects and a 59 MB executable.

Stage budgets, from which the cold debug build takes about 1.8 s for a million lines on 8 cores, 1.4 s of it LLVM `-O0`,
so they miss R-014's gate of 1 s, one million lines per second as the minimum, and are to be set anew with it. The
memory of R-378 and parallel checks, R-015, are the way there, with TPDE once it passes its trial, R-294. Of a debug
build of 84 100 lines in 288 ms, 199 ms ran on one thread, measured under load with 32 threads. The refactor is
estimated to bring it to 130 to 190 ms at 8 threads by parallel checks and lowering, its memory to speed up one thread
by less than 1.15 times, and to save 12,000 to 19,000 of a check's 38,670 instructions a line by doing equal work once,
the weakest of the three estimates. It does not promise the minimum. Measured 2026-12-24 on the reference machine, under
load, with checking and lowering on one thread: a debug build of 843k generated lines took 2.71 s, 311k lines per
second, with a peak of 1.18 GB. Comparable compilers spend 90 to 98 percent of a debug build in LLVM and the link, so
the codegen and link rows decide it:

| stage                         | per core               | 100k lines, 1 core | 100k lines, 8 cores | grounding                                        |
| :---------------------------- | :--------------------- | :----------------- | :------------------ | :----------------------------------------------- |
| read and hash                 | 2 GB/s                 | 2 ms               | 1 ms                | measured warm 3.8 GB/s per core, cold 1.7 GB/s on 16 threads |
| lex and parse                 | 5M lines/s             | 20 ms              | 3 ms                | Odin parses 80 727 lines in 13 ms; measured 3.5 to 4.5M lines/s at 46 bytes per line, lexing alone 7.1 to 9.5M |
| summary and names             | 5M lines/s             | 20 ms              | 3 ms                | syntax only, no types; name interning measured at 366 instructions per line, about 40% of parsing; three tiny compilers 4.7 to 5.2M; the corpus states its import density, one had 174k names in 10.5k import lines |
| fold, syntax only             | 10M lines/s            | 10 ms              | 2 ms                | counts in R-014's frontend row; measured 25 to 37M lines/s |
| signatures                    | 4M lines/s             | 25 ms              | 4 ms                | frontend total over 1M lines/s, R-014; measured 12.5 to 58M without generics, `requires` or defaults, rechecked at P2 |
| body check                    | 1.5M lines/s           | 67 ms              | 10 ms               | Odin checks 80 727 lines in 66 ms; a prototype with generics and `std` templates measured 690k to 728k lines/s, expansion included |
| template expansion            | inside body check      | measured           | measured            | a target set at P2                               |
| IR lowering                   | 2M lines/s             | 50 ms              | 7 ms                | one linear pass; measured 12.5M lines/s on toy IR, 1.2 to 3.8M on three real lowerings, 1.5 to 1.6M with monomorphisation; about 1% of debug CPU |
| LLVM `-O0` debug codegen      | 100k lines/s, gated as LLVM instructions per source line, about 5 | 1000 ms | 140 ms | FastISel; measured 154k lines/s with DWARF at 4.9 LLVM instructions per line, 1.16 us per instruction; 105k to 174k without DWARF, the slowest at 5 IR instructions per line |
| lld link, debug, with DWARF   | measured MB/s, serial  | measured           | measured            | measured about 60 us per 1k lines, 100 objects in 6 ms; `--threads=4` gains nothing at this size |
| LLVM release                  | from measurement       | measured           | measured            | Odin: LLVM is "the slowest part"                 |
| salsa revalidation, body edit | under 3 ms at 1M lines, over the edited files' declaration queries and their dependants; whole-program diagnostics through one root per file over its functions' `function_code` hashes, off the edit path | 3 ms | 3 ms | measured 0.21 to 0.26 ms at 100k declarations on the edit path; every file's diagnostics 1.3 to 1.95 ms at 110k lines in a prototype, 12 to 19 ms projected at 1M, and in the server on 2026-12-26, under load and without the one root per file, 22 to 58 ms of CPU at 100k and 0.23 to 1.1 s at 1M; rust-analyzer 300 ms before durability |
| body edit, rebuilt            | under 8 ms, any size, to the ORC hand-off | 8 ms | 8 ms             | R-016; measured 1.4 to 4.5 ms at 110k on ORC, 16 to 22.5 ms with a relink; Zig 37 to 70 ms |
| save to pending in agent      | under 10 ms from the first inotify event, any size | 10 ms | 10 ms     | R-016, `benches/hot_reload`; 1.3 ms of it the debounce; windows of 2 to 10 ms took 70 to 90% of it |
| body edit, executable rewritten | under 60 ms at 1M lines, off the hot path | 16 ms at 165k lines | measured | R-016's "afterwards"; measured 16 to 22.5 ms at 110k |
| one-file `nya check`, first diagnostic | under 2 ms CPU | 2 ms           | 2 ms                | measured 0.86 ms without LLVM, static LLVM's constructors about 1 ms |
| `nya format`, one file        | 10k lines in under 10 ms CPU; the server's formatting request p99 under 50 ms | 10 ms | 10 ms | syntax and the precedence table only, R-004; a target from P1a, measured by `benches/compile_frontend` |

Memory budgets at one million lines. P0 measures the breakdown per row on the corpus, salsa bookkeeping its own row,
and P4 sets the peak from it:

| what                          | budget | how it stays there                               |
| :---------------------------- | :----- | :----------------------------------------------- |
| source text                   | 40 MB  | one copy, a salsa input                          |
| tokens and nodes              | 150 MB | 5 bytes per token, 13 per node without a span, a `last_token` array adding 4, which the budget counts, about 5 per node in `extra`, no per-node heap; one copy: `declaration_syntax` copies nodes out and the file's node array is not kept past the copy; measured 190 MB used, 250 MB held at 46 bytes per line, over budget, decided at P4; a prototype with generics held 188 bytes per line in file trees and 300 in position-free copies |
| salsa bookkeeping             | measured | its own row from P0, memos and dependency edges by `memory_usage` |
| summaries, tables, signatures | 40 MB  | no positions, no bodies                          |
| checked bodies                | 120 MB | parallel `TypeId` arrays, the expansion's added nodes only, Incremental model and queries; measured 431 MB with a full expanded copy |
| expansions and origins        | 60 MB  | interned per use, origins as parallel arrays     |
| IR                            | measured | in a build all functions' at once, from the one lowering until the modules are written; 131 MB of instructions, 16 bytes each, the other columns not measured; bounded by files in flight if the peak grows, One lowering in a build |
| type pool, interned kinds     | listed | immortal per session, count and bytes, R-003     |
| one compile time evaluation   | 1 GB   | its budget, R-080, an error with the call stack; above 64 MiB in a mapping of its own, The memory system |
| machine code in flight        | 100 MB | written to `out/cache/` and dropped              |
| cold build peak               | 3 GB   | a target until P4 sets it from P0's breakdown, asserted in `benches/compile_cold`, under `mimalloc`, which holds 30 to 55% above the structures' own size on array-heavy phases; a prototype with generics, expansions and `std` but no DWARF peaked at 2.2 GB at 1M lines, 1.9 GB before emission, 1 303 accounted bytes per line, about 1.7 GB expected with one copy per declaration |
| language server steady state  | 1.2 GB | asserted in the simulated session suite          |

### Line budgets

The compiler stays small by rule: each component has a line budget, counted by `cargo xtask lines` as `tokei` counts
code: no comment, doc comment or blank line, no `#[cfg(test)]` item, nothing under `tests/`, `benches/`, `fuzz/`,
`xtask/`, `lib/`, `editors/tree-sitter-nya/`, or `editors/nvim/test/`; Rust and C++ under `crates/`, a crate's
`build.rs`, and its root `src/lib.rs` when no row names it, in the first row listing a path of its crate, and Lua and
query files under `editors/nvim/` count. A file that one row names whole counts there and not in a row whose glob holds
it. The budgets are kept in `benches/budgets.toml` beside the speed budgets, one `[component.<name>]` per row below with
the row's paths as its map from source path to component. A change that pushes a component past its budget fails CI
until a dated decision raises it. An agent may take room from one row and give it to another at an unchanged total, and
may raise a row by up to 2% of what the designer last set, each with a dated entry; any further raise is the designer's.
Tests and tooling, everything the count leaves out but `lib/`, stay under 1.5 times the lines the budgets count, which
`cargo xtask lines` prints and checks. The v1 budgets, for a Rust compiler over LLVM and its own SPIR-V writer, are the
review's table scaled to 100k lines, less the 2.5k the type checker no longer spends on move, destroy and alias checks,
plus the rows for the LLVM facade and `nya bind` added 2026-12-20, which raised the total to 100.5k. Moving control
flow, arrays and slices into `std` and adding expansion raise it to 102.5k, and moving every target, shaders, bare metal
and the debugger into v1 raises it to 110.5k. Writing the five research notes of 2026-12-20 into the spec raises it to
130k, the generator's typed model of 2026-12-22, R-346, to 131.5k, and its re-derivation of 2026-12-22, which added the
formatter, Neovim and path map rows, to 143.5k and 1k, and the generator's row of 2026-12-23 to 147.5k and
`nya_native`'s of the same day to 147.7k, and again on 2026-12-24 to 147.72k. Each raise is a dated decision in
Decisions. The designer's approval of 2026-12-25 raises `nya_native` from 3.72k to 4.9k and with it the total to 148.9k:
about 700 lines for The memory system, which measures 1,026, 80 for the counting allocator, which measures 149, 250 for
LLVM's arena, and the shims of ORC, lld and TPDE. The designer's second of the same day raises it to 5.4k and the total
to 149.4k, for what was measured and LLVM's arena. The refactor of R-378 raises the harness as counted; the change that
brings the code writes its count into the row below and into `benches/budgets.toml`. The memory system brought it from
4,000 to 4,108 lines and its batches to 4,501. The checks on all threads brought the queries from 3,500 to 3,550, and
with long rows and circles of declarations that end without the stack to 3,637 and the type checker from 24,000 to
24,448, the total to 150.48k. LLVM's arena measures 715 lines, 450 over the 250 the designer approved, which raises
`nya_native` from 5.4k to 5.85k and the total to 150.94k, a decision of the agent that the designer confirmed: "allowed
to raise." The brute-force overload oracle of R-186 and R-282 brought the generator from 12,000 to 12,221 lines and the
total to 151.157k, the designer's approval of 2026-12-26. The headers that clang does not end on brought `nya_native`
from 5.85k to 6.16k and `nya bind` from 1.5k to 1.52k on 2026-12-30, 330 lines taken from linking, the total unchanged.
The rules by which an argument, a constant of a shape and a name of a parameter are judged brought the type checker from
24,448 to 24,900 on 2026-12-30, 452 lines taken from linking, the total unchanged, and the errors of a type too large or
nested too deep that a call brings to 25,000 on the same day, 100 more taken from linking. The queries that keep the
mistakes of each name of an outlined file brought the queries from 3,637 to 3,670 on 2026-12-30, 33 lines taken from
linking, the total unchanged. The arms and patterns of 2026-12-30 moved 700 lines out of the diagnostics, which count
1,062 of the 3,000 they had: 600 to the syntax and 100 to the generator, at the same total. What answers memory the
machine refuses took 787 more of linking's lines the same day, 485 for `nya_native`, 6,645, and 302 for the harness,
4,803. The mark on a local took 200 for the type checker on 2026-12-31, 26,700, and the entries on commands took 277 the
same day: 157 for the harness, 4,960, its file lock, a program's own streams and what a trace lost, 80 for the queries,
4,300, and 40 for `nya bind`, 1,560, which leaves linking 7,701. The scope path of a file and the chains
folded ahead took 30 more for the type checker that day, 26,730, which left linking 7,671. Judging
arguments took 160, 26,890, and 500 for overload resolution, 4,000, and the scopes of earlier revisions that a bound of
R-229 counts took 200, 27,090, which left linking 6,811. The tests of `nya test` took 130, 27,220, and 20 for the
queries, 4,320. C's number types took 220: 160 for the type checker, 27,380, 10 for overload resolution, 4,010, 30 for
`nya bind`, 1,590, and 20 for `nya_native`, 6,665, which left linking 6,441. The table of targets took 175 for
`nya_native`, 6,840, which left linking 6,266. Characters, strings and niches took 900 for the type checker, 28,280,
and a program's own operator beside an inherited one 10 for overload resolution, 4,020, which left linking 5,356. The
tables of control forms and places took 449 for the generator, 12,800, the forms behind an operator 40 for the syntax,
6,940, and operands of `noreturn` 110 for overload resolution, 4,130, and 20 for the type checker, 28,300, which left
linking 4,737. Reflection took 410: 340 for the type checker, 28,640, 60 for the queries, 4,380, and 10 for overload
resolution, 4,140, which left linking 4,327. The name `context` took 420 for the type checker, 29,060, and 50 for the
queries, 4,430, which left linking 3,857. The correct programs refused took 890 for the type checker, 29,950, 82 for
overload resolution, 4,222, and 15 for the queries, 4,445, which leaves linking 2,870.

Each row is calibrated against the prototypes' code lines per component, counted by `tokei` over `src/`, code only,
set against how much of that component's v1 scope they cover, then the v1 scope bottom-up (design repo:
`notes/2026-12-22-final-review/engineering.md`). mini-d's 9.3k cover roughly a quarter of the harness, a fifth of the
syntax, 8% of the checker and 7% of the interpreter, the expected shape, infrastructure front-loaded. A row marked
unmeasured is reset at its first measurement, P3's spikes or P10.

| component | paths | lines | basis |
| :-- | :-- | --: | :-- |
| CLI and driver: commands, output forms, query table, `nya mcp`, `nya-sim` | `crates/cli/src/{lib,commands,queries,format_command,fix_command,bind_command,test_command,passed_tests}.rs`, `crates/cli/src/bin/**`, `crates/nya/src/main.rs` | 4.5k | measured 250 to 820 for 7 to 8 commands without JSON; v1 has about 30 commands with R-178's flag forms, help and completions 0.8k, dispatch 1k, R-336's three forms and R-341's trust section 0.5k, R-351's query table generating four surfaces 0.6k, `nya mcp` 0.4k, the warm database attach 0.3k, test and fuzz orchestration 0.5k, `nya-sim` 0.3k |
| harness: simulation, executor, interners, tracing, logger and counters, crash funnel | `crates/harness/src/**` | 4.96k | measured 0.72 to 0.99k with interner, both executors, trace, crash, log and simulated files; adds the lock-free `TypeId` pool 0.4k, `GitRemote` and its seeded remote 0.5k, the watcher with its polling fallback 0.3k, the five traits of processes, environment, sockets, terminal and entropy 0.4k, the shuttle facade, `Budget` and fault probes 0.3k |
| lexer, parser, tree, fold, precedence and shape families | `crates/frontend/src/{syntax,precedence}.rs` | 6.94k | measured 1.1 to 1.5k for the P1a grammar, about a third of v1's; 4.5k for the grammar and tree, 1k for the group graph, families and import rules, 0.5k for recovery, dumps and asserts; Zig's tokenizer, parser and AST are about 8k for a larger grammar |
| formatter | `crates/frontend/src/format.rs` | 2.5k | measured 307 for a slice without width breaking; R-004's 120-column list and pipeline breaking, clause placement and kept comments over the whole grammar; Zig's `render.zig` is about 3k; its own row, since the formatter is a deliverable with its own users |
| scopes, modules, packages, `.ni` | `crates/frontend/src/{loader,project,checkout,summary,interface,outline}.rs` | 6k | measured 0.06 to 0.36k without packages; summaries and scope tables 1.5k, the loader fixpoint and import graph 1k, fetch, repository keys, R-291 and `nya update` 1.2k, the checkout writer about 1k, `.ni` 0.8k, `file.embed` and R-306 0.3k |
| type checker: guards, places, shapes, variance, the conversion memo, layouts and niches, exact literals, language items with native mirrors | `crates/frontend/src/{check,check_ahead,check_lowered,lang,layout,exact}.rs`, `crates/frontend/src/check/**` | 29.06k | types-impl's 4.7k cover about 38% of the static semantics, so 12.5k, times 1.4 for diagnostics with candidates and fixes and the `Error` type, 17.5k; plus Maranget 0.8k, layouts and niches 0.6k, the items and mirrors 0.8k, variance and the per-thread memo 0.4k, `#pure` 0.3k, error-set SCCs 0.3k, exact arithmetic 1k: 21.7k to 23.5k, and one margin |
| overload resolution | `crates/frontend/src/check/{uses,operator_uses,candidates,open_values}.rs` | 4.14k | two passes, tuples and branches that wait for a type, literal classes, postponed literals, return types, reading and writing pairs, defaults in arity, the per-body cache |
| expansion | `crates/frontend/src/expand.rs` | 5k | measured 391 for copy templates without marks or origins; templates 1.5k, hygiene 1.5k, origins, interning, conflicts and `nya query expand` 0.5k each |
| compile time interpreter, reflection, macros, message loop | `crates/frontend/src/{interpret,constant,constant_order,instances,meta,build_loop}.rs`, `crates/frontend/src/{interpret,instances}/**` | 16k | a register VM with heap frames, traps, budget and tail measured 1.2k, about 15% of the bytecode scope; bytecode compiler 3k, VM with the Miri memory model 2k, R-349's reference mode 2k, serializer and canonical encoding 1.4k, `meta` primitives and constructed types 2.5k, macros and the host process 0.6k, the loop's reorder buffer, journal, rounds and checkpoints 2k, the interpreter side of tier-up 0.5k, the walk over the program's instances with what grows in it 0.7k: 14.7k to 15.2k, the slack kept for R-349's unmeasured threaded mode |
| incremental queries, scheduler, on-disk cache | `crates/frontend/src/{database,query,schedule,cache}.rs` | 4.43k | measured 0.16 to 0.44k for about 12 queries; v1 declares about 30 with immortal adapters, `cycle_result` with the rotated backtrace, `file_diagnostics`; the project-owned scheduler and its reverse index 0.6k, the raw-array mapped cache 0.8k |
| diagnostics | `crates/frontend/src/diagnostic.rs` | 2.04k | measured 0.06 to 0.16k for a renderer; R-140's model, secondary spans, edits, JSON, candidate lists closest first; `nya explain`'s long texts are data files, not code |
| IR and lowering | `crates/backend/src/{ir,lower}.rs`, `crates/backend/src/{ir,lower}/**` | 7.5k | measured 0.97 to 1.08k with a verifier over scalars, structs, calls, loops, unions and `tail`, 15 to 20% of v1's |
| LLVM backend, native macros | `crates/backend/src/{codegen_llvm,macro_native,trap_report}.rs`, `crates/backend/src/codegen_llvm/**` | 10.5k | measured 0.45 to 0.76k with ORC, tier-up and an object cache; tier-up sharing the step counter, `linkonce_odr` placement |
| SPIR-V backend | `crates/backend/src/codegen_spirv.rs`, `crates/backend/src/codegen_spirv/**` | 5k | unmeasured; reset after P3's compute shader spike |
| linking, targets, C import, packaging, runners | `crates/backend/src/{link,package,asm,c_import}.rs`, `crates/cli/src/runner.rs` | 3.857k | unmeasured beyond the lld shim; 1.5k of it the runners of R-287, qemu-user, qemu-system with the serial state channel, Wine, adb, WebDriver BiDi and the WebSocket |
| `nya bind`, C headers to `.ni` | `crates/backend/src/bind.rs` | 1.59k | unmeasured; reset after P3's SDL3 spike |
| `nya_native`: LLVM facade, C++ shims, signal handler, memory, counter of allocator calls | `crates/nya_native/**` | 6.84k | measured 0.6 to 0.7k of Rust and up to 101 lines of C for a facade over the slice, ORC and lld; the `SimpleRemoteEPC` and `MemoryAccess` shims, `CodeGenABITypes` and the temporary `OrcTargetProcess`; the memory system, the counting allocator, LLVM's arena and TPDE's shim |
| debug info: the origin policy, inlined frames | `crates/backend/src/debug_info.rs` | 2.5k | unmeasured |
| debug adapter, record and replay | `crates/backend/src/debug_adapter.rs` | 4k | unmeasured; reset at P10 |
| hot reload, compiler side | `crates/backend/src/hot.rs` | 2.5k | measured 0.1 to 0.17k for one patch path; revisions, coalescing, deleted-function stubs, signature patches with the caller frame check, the socket and token |
| language server | `crates/lsp/src/**`, frontend `completion.rs`, `editor.rs`, `rename.rs`, `importers.rs` | 7k | measured 0.17 to 0.26k for diagnostics and hover; completion with speculative expansion, definition, references, rename, symbols, semantic tokens, formatting, code actions, the custom requests, cancellation, the macro host |
| `nya doc` | `crates/documentation/src/**` | 1.5k | unmeasured |
| generator with its typed model, fuzzer, reducer, brute-force oracles | `crates/fuzz/src/**` | 12.8k | measured 0.26 to 1.29k, 1.2k for the P1a slice's generator and model; this repository's P1a generator without its model 2.06k, 2026-12-22; the generator and model grow with every phase to the whole language, 5k; the brute-force resolver, the exhaustiveness enumerator and the reference scope-set resolver 1.2k; 20 target bodies 1k; reducer and mutator 0.8k; measured 8.18k on 2026-12-23 with the generator of the interpreter's bodies, about 10k estimated with the generators of the open work |
| total, Rust and C++ | | 151.157k | |
| Neovim plugin, R-402 | `editors/nvim/**` | 1k | filetype, parser build and registration, `vim.lsp.config`, format on save and the `:Nya` commands with the quickfix list, about 0.55k of Lua; highlight, injection, fold and text object queries about 0.3k, the text objects' Lua about 0.1k; its headless test outside |

R-378's per-stage dumps, probes, log events and counters are inside each stage's row, about 5% of it. `std`, the
tree-sitter grammar, `xtask`, the checklist test and every other test stand outside the budget; the executor side of hot
reload, `std/hot`, is nya and counts under `std`.

The total aims at 100k lines; a little past it is fine, and 151.157k of Rust and C++ with 1k for the Neovim plugin is
accepted. A component past its own budget still fails CI until a dated decision raises that budget.

## Security

Building a program runs its compile time code, which is pure, R-078: it reads source and embedded files and can only
ask the build for effects. Opening a program in the editor runs the same pure code and never carries out the build's
requests, R-081, and the message loop's writes and runs stay in its journal there. Compile time code comes from the
project and its vendored packages, and `build.nl` requests come from the project, as with `build.zig`, `build.rs` and
`make`. Vendoring by commit is the supply chain pin: the submodule's recorded commit is the truth, so a tag moved
upstream never changes a build, and the build of a fresh clone, which fetches, fails naming both commits, R-286.
Fetching runs nothing: a checkout runs no hook, follows no nested submodule and refuses escaping symlinks and the paths
of git's clone-time bugs, R-292, and the language server never fetches, R-081. Platform modules are granted per package
and per module, R-132, so a dependency cannot reach the network unless the build granted it. `file.embed` stays inside
the calling file's repository, R-105, so a dependency cannot bake a secret of the machine into what it builds. A
vendored package's `build.nl` never runs on its own, and its requests to run a process or write outside `out/` need a
grant of the root, R-307. No build output is ever an input, R-260, so a build cannot rewrite its own source. A user
macro of the project runs as native code inside the compiler's process, R-274, bound as all compile time code is: pure,
R-078, refused what cannot run at compile time, R-077; a vendored package's macros run in the interpreter unless
granted, since purity is checked on nya, not on machine code, and in `nya lsp` native macros run in a child process,
R-081. Purity guards determinism and the build, not trust: a dependency's run time code is trusted as much as one's own,
and runs with whatever the program may do. The step and memory budgets stop a runaway evaluation. Nothing is logged
beyond diagnostics and the local crash report, which holds file hashes, never file contents. `unsafe_code` is forbidden
in every crate and allowed only in `crates/nya_native`, the tree-sitter grammar's loader included.

The hot reload agent links machine code into the running program, so any process reaching its socket could run code as
the program: the socket is owner-only and token-checked, R-353, and so is the warm database's, R-351. Text a dependency
writes reaches the reader, often an agent, as data: every diagnostic carries its `source`, the compiler, `std`, the
project or the package path of the compile time code that emitted it, a vendored package's message renders with that
path in front and is capped at 1 KiB, and program and test output is an `output` event, never a diagnostic.

## Failure modes

1. Source does not parse: diagnostics with file, line and column, exit 1, no executable written.
2. A file lacks its `scope name;` first line: a compile error whose fix inserts `scope <file name>;`, R-238, R-141.
3. A use fits no overload or several: an error naming every candidate, R-186.
4. `nya format` meets a file with parse errors: the file is left unchanged and named, exit 1; the tree is lossless, so
   a comment never stops it.
5. Compile time code exceeds its step or memory budget: an error with its call stack; the build fails; the language
   server shows it as a diagnostic and stays responsive.
6. Compile time code reaches what cannot run there: an error at the call naming the path, R-077.
7. A message loop handler reports an error: the build fails before the executable is written, R-260.
8. A file read fails: a diagnostic naming the file, no crash.
9. An internal panic, memory the machine refuses, The memory system, a module LLVM fails on, or a signal in LLVM or,
   from P8, in the lld linked into `nya`: an internal error on stderr with a crash report under `out/crash/compiler/`,
   the replay command and where to send both, the summary its only event, exit 4, R-336, R-337. After a panic the other
   jobs finish; after a signal they run on until the report is written, which ends the process.
10. The hot reload agent's socket drops mid-patch: the program keeps its old code and `nya watch` reconnects.
11. A layout change hits live data under hot reload: `main` reruns with the context kept, printing each field carried
    over, added or dropped, R-029.
12. A shader entry reaches a CPU-only construct: an error at the entry naming the path, R-091.
13. A GPU program runs where no Vulkan driver is: one error that names the missing driver, R-406.
14. A trap at run time, any `meta.TrapKind`: the crash handler runs with the stack trace of R-242, R-121, and no wrong
    value continues.
15. A feature parsed but not yet compiled: a diagnostic "not supported yet: P<n>" at its location, naming the phase
    that brings it, fail closed.
16. Two imported scopes declare a pattern of one shape: an error at the import naming both, R-270.
17. Adjacent operators whose groups have no path between them: an error whose fix adds parentheses, R-269.
18. An expansion, value or type that needs itself: the cycle error of R-198, naming each step.
19. A git import fails to fetch, the host unreachable, the fetch cut off or offline: a diagnostic at the import naming
    the host, the repository and the commit, no partial clone kept under `vendor/`, never a partial build, and the
    next load tries again, R-286.
20. A git import's `@` names a tag or commit the repository lacks, or names a branch: a diagnostic at the import
    naming the `@` and the repository, R-286.
21. Two packages import one repository at different `@`s and the root imports it at none: a compile error naming both
    import chains, whose fix inserts the root import; with a root import, a warning per disagreeing package, R-291.
22. A run on another target whose runner is missing, or a pair no runner covers: an error naming the target and the
    runner it needs; `nya build` still writes the output, R-287.
23. The build's message loop adds a scope in a round past its `round_limit`, or starts a second round with none
    stated: an error naming the scopes that round added, R-260.
24. A git import's `@` and its submodule's recorded commit disagree, or the tag has moved upstream, which only the build
    of a fresh clone asks: the build fails naming both commits, and only `nya update` moves the submodule, R-286.
25. A dependency's tree holds a hook, an escaping symlink, a `..`, carriage return or `.git` path, or two names
    differing by case, or the repository is SHA-256: the checkout refuses it with a diagnostic naming the path or the
    format, runs nothing and keeps nothing, R-292.
26. A fetch is refused for lack of credentials, or the remote is SSH: a diagnostic naming the host and how to set up an
    HTTPS credential helper; the language server never prompts, R-286, R-081.
27. `nya lsp` meets a repository missing under `vendor/`: a diagnostic at the import offering `nya build`, no fetch,
    R-081.
28. A native macro crashes inside the language server: its host process restarts and the crash is a diagnostic at the
    macro's use, R-081.
29. `file.embed` escapes its repository through `..` or a symlink, or reads a file another package owns: a compile
    error naming the path, R-105.
30. A vendored package's code asks the build to run a process or write outside `out/` without a root grant: an error
    naming the package and the request, R-307.
31. A connection to the hot reload agent's socket or the warm database's presents no token or a wrong one: it is
    closed and logged, and the program runs on, R-353.
32. Lowering emits IR the verifier rejects, in the compiler's debug or fuzz build: an internal error naming the
    function, the opcode and the broken rule, R-347.
33. A build's environment fails, a linker process that does not start, dies or cannot write, an object or executable
    that is not written, or an executable that does not start: `N0028` at the root file naming the tool or the path,
    exit 3, no crash report, the last build's executable left as it was, R-337.
34. The linker refuses the objects, an imported symbol no library defines or one that is no function, as `errno`:
    `N0029` at the root file with the linker's words, exit 1, R-337. `cc` exits 1 for this and for mode 33 alike, and
    its words hold the program's symbols and paths, so its exit codes alone decide: a link that exited 1 runs once more
    and is followed by a control, the same linker writing the same path from the same files copied as data, and it is a
    refusal only when it exits 1 again and the control succeeds. Until P8 an `ld` that a signal ends each time over
    these objects and never over the control, under gcc's `cc`, reads as a refusal. A symbol codegen cannot declare,
    R-057, never gets this far: it is `N0013` at its `@c_import`.
35. A signal ends the program under `nya run`: `N0027` at the root file after what the program wrote, exit 1, R-337;
    once a write of its output failed, `N0028`, exit 3.

### Observability and accessibility

Diagnostics carry spans, each with its byte range, its line and column with their ends, and the text it covers, so a
cached result's declaration-relative span is resolved once when it is printed. Compile time errors carry the compile
time call stack. A name, field, variant, overload or import that does not resolve lists every candidate of the right
kind the scope tables hold, closest first, and each edit is `certain`, which `nya fix` applies, or `suggested`, which it
never applies, R-141; a diagnostic with an edit has a help saying what it does, which `check` asserts. A run time trap
reaches the crash handler with the stack trace, R-121, R-242. A failing integration test prints the compiler's stderr
and the program's output. The compiler's own trace, crash reports and query counts are above.

Diagnostics render through the compiler's own renderer in `crates/frontend/src/diagnostic.rs`, rustc's layout over a
line index built once per file, a binary search per span, never one that rescans a file per span; 10k diagnostics
render in under 10 ms, a budget in `benches/budgets.toml`. It needs no adapter from R-140's model, secondary spans in
any file, edits and JSON spans included. Measured 2026-12-22, 10k diagnostics on 1 000-line files: 5.8 ms, 0.58 us
each; codespan-reporting 43 ms, the fallback if the renderer slips; ariadne 71 ms; miette 0.74 s, and 6.9 s on 10k-line
files, since it rescans from the file's start per span, so it is excluded (design repo:
`experiments/bench-io/REPORT.md` 5).

A cached result names a place outside its own declaration by that declaration, the span relative to it, and the
diagnostic's own file by `FileId(0)`; both become a file and its bytes when the diagnostic is printed, so a secondary
span in another file leaves the result position-free, R-381. The text forms show a control character of a source or a
message as its picture, `U+2400` onward, and a C1 control or a bidirectional override as `U+FFFD`, so neither can
drive the reader's terminal or reorder a line. The JSON line of every event writes each of them as its escape,
`\u001b` or `\u202e`, so it drives no terminal either and parses back to the text as written.

An underline covers the terminal cells of its text, a wide character two, a combining or zero-width one none, a tab up
to its stop, while the columns printed stay bytes, R-140. A span over several lines is underlined on its first line,
the mark followed by `continues to line <n>`, and on its last up to its end, where its label stands; the lines between
show as `...`. Where a diagnostic's spans and edits lie in more than one file, each edit shows its own
`--> file:line:column` under its help. A line of more than 120 terminal cells, the width of a formatted one, R-004,
shows 120 of them around its mark, 40 before it, `...` where it is cut, whatever the terminal's width, so the text of a
run depends on its input alone and a diagnostic in a minified file costs what any other does. The JSON event is built
from the spans alone and never from the drawing: its texts are whole and its columns bytes.

There is no UI. Diagnostics carry `file:line:column` and render plain without a terminal, with colour never the only
signal, so screen readers and editors parse them. JSON output serves every other tool.

## Workflows

- Hello world: write `hello.nl` opening with `scope hello;`, run `nya run hello.nl`. No project file.
- A project: a directory with `build.nl` and its modules, `nya build`.
- A cross build: `nya build -target aarch64-windows`, from any host.
- Running on another target: `nya run -target aarch64-android` installs and starts it through `adb`, R-287.
- A dependency: write `scope "github.com/someone/engine@v2.1.0"`; the first `nya build`, `run`, `check` or `test`
  fetches it into `vendor/` as a submodule, and the editor reports it missing until then. To move it, change the `@`
  and run `nya update github.com/someone/engine`.
- Mirroring: point git's `url.<base>.insteadOf` at the project's own forge, and every fetch goes there.
- Watching the build: a `for message in build.messages(builder, game)` loop in `build.nl`, R-260.
- A shader: write it beside the code that uses it, embed `gpu.spirv(entry)` as a constant, test it on the CPU.
- A bug: read the trap's printed scope; set a probe on the running program, record the run, replay it.
- A simulation: grant the core nothing so it is pure, substitute the simulated platform in a `test` build, run seeds.
- A compiler bug: run the replay command from the internal error, reduce it, commit it under `tests/regressions/`.
- Editing: point the editor at `nya lsp` and the tree-sitter grammar in `editors/tree-sitter-nya/`.

None are broken; there is no prior version.

## Dependencies

Each is pinned exactly in `Cargo.toml` from the change that first uses it. The command line has no parser crate: `clap`
cannot read R-178's flags, `-name value`, `+name` and `-/name`, so `crates/cli/src/commands.rs` declares every command
and flag once and parses, prints help and writes shell completions from that table, beside the query table of R-351.

| crate                                   | why                                                        |
| :-------------------------------------- | :--------------------------------------------------------- |
| LLVM, clang and lld, through `inkwell`  | all code generation, ORC hot reload, debug info, C, the C ABI, linking, R-069, R-303; one exact point release |
| clang's C++ libraries, through `crates/nya_native/src/c_abi.cpp` | the classification of every C signature, R-303, by `CodeGenABITypes`, copied into flat tables; `cc` builds the shim |
| clang's C++ libraries, through `crates/nya_native/src/clang.cpp` | `nya bind`, R-304: the preprocessor, the syntax tree and the record layouts, copied into flat tables; `cc` builds the shim |
| `llvm-sys`, its `orc2` module           | ORC's LLJIT, which `inkwell` lacks, inside the facade of `crates/nya_native` |
| `inkwell` 0.11.0; `llvm-sys` 231.0.6 | the LLVM 23.1.7 C API, feature `llvm23-1-prefer-dynamic` in development, `llvm23-1-force-static` from P8 |
| `salsa` 0.29.0                          | incremental queries shared by compiler and language server |
| `lsp-server` 0.10.0, `lsp-types` 0.97.0 | the synchronous LSP scaffold rust-analyzer uses, no async  |

lld links every object format, and `object` reads C archives. LLVM, clang and lld are linked into `nya` by `build.rs`,
with the musl, glibc stub, mingw-w64 and bionic headers under `vendor/`, R-011, R-013. Building `nya` from source then
needs a C and C++ compiler and static LLVM, clang and lld libraries of the pinned point release, which a rolling
distribution's shared LLVM does not give. The project's devenv gives them: `devenv.nix` builds LLVM, clang and lld
23.1.7 from the `llvmorg-23.1.7` release on the nixpkgs revision `devenv.yaml` pins, `devenv.lock` holding its inputs,
with the shared `libLLVM` and every LLVM, clang and lld component also as a static archive, and exports
`LLVM_SYS_231_PREFIX`, with `bin/llvm-config`, `bin/clang` and the archives. `crates/nya_native/build.rs`, when the
feature of the crate's LLVM parts is on, reads `llvm-config` from that prefix, never from `PATH`, and stops with
`LLVM_SYS_231_PREFIX unset: enter the devenv, devenv shell` without it and with `LLVM <found> found, 23.1.7 required:
the devenv's LLVM, PROJECT_SPEC Week 1` on any other version, and `cargo xtask ci` checks it with the tools. Development
links the shared library; from P8, where lld and clang move into `nya`, and for any `nya` built for someone else, `nya`
links the static archives. Using `nya` needs none of it. They are audited in the linking phase. The LLVM major moves at
most once a year, by a dated decision gated by P8's cross-target examples and P10's three-way differential, since each
upgrade touches code generation, debug info and ORC at once and `inkwell` may trail a new major, though 0.11.0 shipped
two months after LLVM 23.1.0; the LLVM build is a Nix store path cached by the pin, never rebuilt per change. Running a
program on another target needs that target's runner on the host, R-287: `qemu-user`, `qemu-system`, Wine, `adb` or a
headless browser, which `nya` finds and never ships; the devenv gains them before P8. The tools come from the devenv
too. `benches/budgets.toml [tools]` holds the versions of those it names, which `cargo xtask ci` checks, `cargo xtask
fuzz-smoke` checks the nightly, and `devenv.nix` alone pins Rust, mold, ripgrep and git. They are Rust stable 1.100.1
with `clippy`, `rustfmt`, `rust-src` and `llvm-tools`, the fuzzing nightly `nightly-2026-12-19` through `cargo xtask
fuzz` and `cargo xtask fuzz-smoke`, its directory named in `NYA_FUZZ_TOOLCHAIN` and its component `miri`, which runs the
tests of `memory.rs` by `cargo miri test --package nya_native --lib` under `MIRIFLAGS="-Zmiri-tree-borrows
-Zmiri-ignore-leaks"`, since `crossbeam-epoch` breaks the stacked model and keeps blocks of its own at the end, the
`tree-sitter` CLI 0.26.9, `cargo-fuzz` 0.13.2, `cargo-mutants` 27.1.0, valgrind 3.25.1, which `gungraun` runs under,
Neovim 0.13.0, nixpkgs' `neovim-unwrapped`, for the plugin's headless test in `cargo xtask ci` from P0, R-402,
PROJECT_SPEC, Decisions, `gitleaks` 8.30.1 and `typos` 1.53.0, which `cargo xtask ci` and the pre-commit hook read a
change with, sccache 0.21.0, mold, ripgrep and git. The worktrees of a machine share one compiler cache: `RUSTC_WRAPPER`
is the devenv's `compiler-cache`, `xtask/src/compiler_cache.rs` over the pinned sccache, on the local disk alone,
`~/.cache/project-nya/`, at most 10 GiB. It serves the Rust dependencies, never a crate of a checkout, no C or C++, and
no compile whose outputs take more than 64 MiB compressed. Compiles run in the build that asks for them, and where the
cache fails the compiler runs without it. Release `nya` under one `SOURCE_DATE_EPOCH` is equal to the byte with cached
Rust dependencies and without. A cached dependency can hold the path of the checkout that built it, as `serde_core` does
through `OUT_DIR`, without effect on the program. There is no rustup and no `rust-toolchain.toml`, and no tool comes
from the machine. For `cargo xtask archives`, R-404, the devenv exports `NYA_ARCHIVE_CLANG`, its clang without Nix's
wrapper, whose own flags would end in the archives, and `NYA_ARCHIVE_HEADERS`, one prefix joining glibc's headers and
those of the desktop libraries SDL opens at run time.

Further dependencies, pinned exactly at the versions measured 2026-12-22 on rustc 1.100.1: `crossbeam-deque` 0.8.8 for
the executor; `rustc-hash` 2.1.5 for the unseeded maps that stand until the refactor of R-378 has replaced them;
`hashbrown` 0.17.2, `default-features = false`, for the interners' `HashTable`, the version `salsa` 0.29.0 and `naga`
31.0.1 take, so the tree holds one copy, whose names live in the never-moving chunks of Interned ids and arenas, written
here, and which stands nowhere else; `mimalloc` 0.1.52 as the global allocator of the `nya` binary only, set in
`crates/nya`, system malloc in tests but in the one binary that counts allocator calls, Gates of memory and threads,
where it is a dev-dependency, and with its `override` feature LLVM's allocator too if the spike of its arena fails;
`notify` 9.0.1 and `notify-debouncer-full` 0.8.0 for the file watcher; `xxhash-rust` 0.8.21 with `xxh3` for content and
cache hashes; `memmap2` 0.9.12 and `bytemuck` 1.25.2 for the mapped cache; `cc` 1.15.0 as a build-dependency of
`crates/nya_native`, for its C and C++ shims and, behind its `tree_sitter` feature, `parser.c` and `scanner.c` in
`editors/tree-sitter-nya/src/`; `getrandom` 0.4.4 for the `Entropy` trait, used only in `sim.rs`; `object` 0.41.1,
`read` and `write`, for C archives and the small objects the backend writes without LLVM; `rspirv`
`0.13.0+sdk-1.4.341.0` for the shader backend; `naga` 31.0.1 with `wgsl-in`, `wgsl-out`, `spv-in` and `spv-out` for
WGSL, R-094, both on `spirv` `0.4.0+sdk-1.4.341.0`; `divan` 0.1.21, and `gungraun` 0.20.1 with `gungraun-runner` 0.20.1,
for benchmarks; `libfuzzer-sys` 0.4.13 and `arbitrary` 1.5.0 with `derive` for fuzzing; `shuttle` 0.9.12 behind `--cfg
shuttle`; `serde_json` 1.0.157 for JSON output; `unicode-width` 0.2.3, `default-features = false`, the table rustc
underlines by, for the terminal cells of a diagnostic's source text, a dependency of `crates/frontend`; `regex` 1.13.2,
the version the tree already holds, for the golden runner's `~ ` pattern lines, a dev-dependency of `nya-tests` alone;
and `gix` 0.91.0 with `rustls` 0.23.49 for git imports, R-286: a pure-Rust git client over TLS, so cloning needs no
system git or OpenSSL. `gix` takes `default-features = false` and `blocking-http-transport-reqwest-rust-tls`, `sha1` and
`parallel`; `rustls` uses its default provider, `aws-lc-rs`, the faster of its two and the one it maintains first, at
about 15 s of a cold build of `nya` and none after. Certificates come from the system's store through
`rustls-platform-verifier` 0.7.1. `tree-sitter` 0.27.3 is a dependency of `crates/nya_native` and `crates/fuzz`, each
behind its `tree_sitter` feature, for the parser differential, R-007, and `tree-sitter-language` 0.1.9, whose
`LanguageFn` it takes a language from, of `crates/nya_native` alone. Behind it `crates/nya_native` holds the one `extern
"C"` declaration of the generated parser and the one `from_raw` over it, and returns a safe `tree_sitter::Language`; its
`build.rs` runs the pinned `tree-sitter generate`, copies `scanner.c` from beside `grammar.js` into
`editors/tree-sitter-nya/src/`, as the tests and `:Nya parser` do, and compiles it there with `parser.c` through `cc`.
`crates/fuzz`'s feature turns that one on and never the crate's LLVM parts, so `crates/fuzz` stays without `unsafe` and
such a fuzz build without LLVM; `nya-tests` reaches the grammar through `crates/fuzz`; 0.27.3 loads the pinned CLI's ABI
15 `src/parser.c`, measured in PROJECT_SPEC, Decisions, or the pin moves by a dated decision. `toml` 1.2.3, checked on
crates.io 2026-12-22, is a dependency of `xtask` and a dev-dependency of `nya-tests` only, and the `sources` globs are
matched by `xtask/src/lines.rs`'s own `**` and `*` matcher. `syn` with `full` and `visit`, over `proc-macro2`, is a
dependency of `xtask` only, for `cargo xtask hash` and `cargo xtask structure`, pinned at the versions crates.io listed
the day the skeleton added them, 2026-12-22: `syn` 3.0.10 and `proc-macro2` 1.0.107 with `span-locations`; `hash` hashes
the `proc-macro2` tokens of the test's function item, which hold no comments but its doc comments, with `xxhash-rust`'s
xxh3-128. `aws-lc-rs` 1.20.0, already in the tree under `rustls`, is pinned as a direct dependency of `crates/backend`
for the `.apk` signatures, R-300; the certificate's DER and the zip are written in `package.rs`. The web runner speaks
WebDriver BiDi and the state channel's WebSocket over `std::net` in `runner.rs`, through `LocalSocket`'s TCP form, with
no crate. Line coverage is `-C instrument-coverage` read through `cargo xtask coverage`, a command not written yet, by
the component `llvm-tools` of the devenv's stable, listed in `devenv.nix`, so its profile format matches rustc's LLVM.
The shader tests take `spirv-tools` and `spirv-cross` 1.4.363.0, `sdl3` 3.4.20, `vulkan-loader` and `vulkan-headers`
1.4.363.0, `mesa` 26.3.2 for lavapipe and `vulkan-validation-layers` 1.4.363.0 from the devenv's nixpkgs, and the
`shader` fuzz target reads its modules back with `naga`. The tests start their programs through `prlimit` of the same
nixpkgs' `util-linux` 2.42.4, which `NYA_PRLIMIT` names. Exact literal arithmetic, R-262, R-310, is own code,
`crates/frontend/src/exact.rs`: schoolbook big integers up to 65,536 bits, rationals and correctly rounded `f32` and
`f64` conversion, since the values are small, compile time only and their rounding rules nya's to state; `num-bigint`
0.4.8 and `num-rational` 0.4.2 are dev-dependencies only, the oracle of its property tests. `gix` fetches and runs the
user's credential helpers; it has a checkout but no submodule editing, so `nya` writes the tree, `.gitmodules` and the
gitlink itself, R-292. Fetches name a full commit id, since git fetches nothing by a prefix.

Not dependencies: `proptest` and `loom`, since properties draw from the seeded generators and concurrency runs under
`shuttle`; `boxcar`, since the interners' chunks are written here; `smallvec` and `arrayvec`, Data-oriented layout;
codespan-reporting, ariadne and miette, Observability and accessibility; serde formats, rkyv and salsa's `persistence`
for `out/cache/`, Incremental model and queries; the `ignore` crate and blake3, unless a cache crosses a trust boundary;
jemalloc, which does not build for MSVC, and snmalloc, which doubled its resident memory at 4 threads. Measured
2026-12-22 on cross-thread query-result churn at 4 threads: glibc's malloc took 2 to 3.5 times the CPU of mimalloc,
while array-built phases do not see the allocator (design repo: `experiments/bench-data/REPORT.md` 1).

The engine's UI, P12, shows its tree to screen readers through AccessKit, which covers AT-SPI on Linux, UI Automation on
Windows and `NSAccessibility` on macOS. `nya` itself does not link it. It is taken as its C library, `accesskit-c`
0.24.0, released 2026-12-06, from the release archive `accesskit-c-0.24.0.zip`, sha256
`648da01c966ad94aef91d15b3af3ffb1f988c137368608b441e3ca4e949cc186`, since building it would need cargo beside the
engine; it lies under `vendor/` with its `SOURCE`, R-302, and is bound by `nya bind` as R-403's libraries are.

## Porting nyangine: one form each

The port table, one nya form per C form, R-190, is under Porting nyangine, in Toolchain and build.

## Syntax decisions

`examples/overview.nl` is the whole language in one file, top to bottom, every section a function its `main` calls. It
is target syntax and does not compile yet. The pieces below are the ones the compiler design leans on. Every file opens
with its scope line, R-238; only comments stand above it.

```nya
scope hello;

const io := scope "std/io";

const main := fn() {
    io.println("hello, world");
};
```

Option and result are ordinary unions in `language/core`, `Option(T)` and `Result(T, E)`, in every file without an
import. `language/core` declares the `?T` shorthand and the postfix `!` and `?` over them as operators, R-236, R-192,
and `if`, `while`, `for` and `unroll for` as operators whose patterns take blocks, templates over the core `switch`,
`loop` and labelled `block`, R-267, R-275. The snippet is the target form: the clause on what follows `else` stands in
the file once the parser takes it.

```nya
//! lib/language/core.nl
scope core;

pub const Result := union(T: type, E: type) {
    @implicit value: T;
    error: E;
};

pub const type.(?_) := fn(T: type) -> type {
    return Option(T);
};

pub const (if _ {_} else _) := fn(condition: b8, $then: meta.Code, $otherwise: meta.Code) -> meta.Code
requires (otherwise.kind == .block or otherwise.word == "if")
{
    return quote { switch $condition { case true: $then; case false: $otherwise; } };
};
```

Binding is declared, R-269: `language/core` names precedence groups in one literal the syntax pass reads without running
code, and an operator joins a group with `@precedence`. Groups form a graph, so `a + b << c` and `a < b == c` parse,
and two adjacent operators whose groups have no path between them, as `a & m == 0`, need parentheses. Trimmed:

```nya
pub const PRECEDENCE := meta.precedence_groups(.{
    .multiply = .{ higher_than = .{ .add } },
    .add = .{ higher_than = .{ .shift } },
    .compare = .{ higher_than = .{ .equal }, associativity = .none },
    .not = .{ higher_than = .{ .and, .or } },
});

@precedence(.range)
pub const (_ .. _) := fn(start: $T, end: T) -> Range(T)
requires T: Addable
{
    return .{ start = start, end = end };
};
```

Arrays and slices are `language/core` types, R-277: `u8[3][4]` is three rows of four, read `grid[row][column]`,
`Slice(*T)` reads and `Slice(*mut T)` writes, and an index is a place like a field: `let x := xs[i]` copies and
`&mut xs[i]` points into the buffer, R-278.

Reading one is matching a pattern, R-212.

```nya
const config_require := fn(path: String, memory: *mut arena.Arena) -> Config {
    return switch config_load(path, memory) {
        case .value(config): config;
        case .error(_): unreachable(f"no valid config at {path}");
    };
};
```

A parsed type, R-044. Fields are public, so the guarantee that an `Email` was parsed comes from the conversion rule:
only the scope declaring `Email` may write `Email.(address)`.

```nya
//! email.nl
scope email;

const error := scope "std/error";
const text := scope "std/text";

pub const Email := distinct String;

pub const parse := fn(address: String) -> Result(Email, error.Error) {
    if text.find(address, "@") is .none {
        return .error(error.create(.invalid_input, "email has no @"));
    }
    return Email.(address);
};
```

Overloads, defaults and free operators, R-186, R-063, R-192. One name over two return types, which an annotation
picks; a trailing default read at the call site; an attached operator with its type first and a free one with the
scalar first, which `3 * price` resolves to.

```nya
const origin := fn() -> f32x3 {
    return .{ 0, 0, 0 };
};

const origin := fn() -> Transform {
    return .{ position = origin() };
};

const Entity.heal := fn(entity: *mut Entity, amount: u32 = HEALTH_MAX - entity.health) {
    entity.health += amount;
};

const Price.(_ * _) := fn(price: Price, count: s64) -> Price {
    return .{ cents = price.cents * count };
};

const (_ * _) := fn(count: s64, price: Price) -> Price {
    return price * count;
};

const warn := fn(message: String, site: meta.Location = meta.caller()) {
    log.warn(f"{site.file}:{site.line}: {message}");
};
```

The build, R-008, R-130, R-132, R-246, R-260. It runs at compile time, declares policy as data, reads the program it
builds and watches it through its message loop. The empty grant is the overview's form of a pure module.

```nya
scope build;

const .{ build, iter, meta } := scope "std";

const LAYERS := String[_].{ "std", "base", "simulation", "game" };

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    build.grant(builder, "src/game", .{ "std/file", "std/thread" });
    build.grant(builder, "src/simulation", .{});
    for message in build.messages(builder, game) {
        switch message {
            case .linked(artifact): build.copy_file(builder, artifact.path, "dist/game");
            case _: {};
        }
    }
};

@check
const layering_check := fn(program: *meta.Program) -> Slice(*meta.Diagnostic) {
    return meta.imports(program)
        |> iter.filter(fn(edge) layer_index(edge.target.path) > layer_index(edge.source.path))
        |> iter.map(fn(edge) meta.Diagnostic.error(edge.location, "import of a higher layer"))
        |> iter.collect(meta.arena());
};
```

The stated scope name binds nothing inside its file, R-238, so `build.nl` binds `build` from `std`, and an empty grant,
or none, makes a module pure, R-130.

# Open questions of the compiler

None is open. The agent decides a new one at once, in its requirement and in Decisions, in `PROJECT_SPEC.md`; only a
requirement of the designer's that cannot be met waits, under Questions in `TODO.md`.
