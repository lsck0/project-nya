# nya

nya is a language built to be simulated. A program is a function from its inputs to its outputs, and every effect it has
goes through a per-thread `context`, so a test swaps the context for a simulated one and every run replays exactly from
its seed. It is a small procedural language of scopes, functions, types and values, every one a first class value,
written in a data-oriented style: plain structs, functions over batches of them, sized scalars, arenas, errors as values
and explicit cleanup. It compiles fast and patches a running program on every edit. One language writes the program,
its build, its scripts, its data files and its shaders. Its first large program is the nyangine engine, ported from C:
its general modules become the standard library and the rest ships beside it as the engine.

nya's design is three files, one requirement id space across them: `LANGUAGE_SPEC.md`, how the language and its
`nya` command work; `COMPILER_SPEC.md`, how the compiler is built; `PROJECT_SPEC.md`, how the project is worked on,
its conventions, layout, plan and the dated log of every decision. A requirement lives in the file of what it binds:
how the compiler is built is in `COMPILER_SPEC.md`, everything a program or its author meets is here. A section named in
one file may live in another; its name is unique across the three. The conventions every change follows are How to use
these documents, in `PROJECT_SPEC.md`. The whole language in one tour will be `examples/overview.nl`, which the designer
brings before P6, What is reused.

## Purpose and principles

### What it is for

nya is the one language for every kind of program its author writes, the range nyangine covers today: games, desktop
applications, server rendered web applications with their database, templates, jobs and mail, TUI and CLI programs, all
composing in one program. It is for one programmer or a small team writing an engine, a tool or a service in the style
of Tiger Style C: sized scalars, arenas, errors as values, explicit cleanup, compile time execution and typed-tree
macros instead of a preprocessor. It sits beside Zig, Odin and Jai, and takes its metaprogramming from Jai: most code
runs at compile time as well as at run time, the build is a program in the same language, and a macro is a function
that runs at compile time.

Code is plain and straightforward, verified by simulation testing, fuzzing and benchmarks rather than by proofs.
Rattle makes the same bet on machine-checked evidence with proofs; nya makes it with runs, and What a passing run
guarantees says what a green run means. Any function tagged `#test` is a test, and nothing more is needed to run it.
An operating system, a web browser or a web application running in one, written in nya, is technically possible, R-180
to R-182, R-285, but none is a goal yet. A target has pointers of 32 or 64 bits, R-012, so a microcontroller such as the
ESP32-C3 is one.

The end state is one project. The compiler is written and nyangine is ported to it, the port's modules written ahead of
the compiler since 2026-12-23 and counted as ported only at their phases, How a module moves. The engine already holds
the knowledge, the patterns and the code, so the port translates it canonically, one C form to one nya form, and runs
its tests until they pass, R-190, R-191. nyangine's general modules become the standard library, and the engine ships
with the compiler beside it, as Jai ships its modules, all one project. The port writes each engine module anew in nya;
the C nyangine, built in its own repository, is the oracle whose outputs per seed the ported modules must equal, R-191.

### Principles

The language makes one bet: a program is a pure function of its inputs, and every effect crosses `context`. A second
bet serves the first: a compiler fast enough to stay beside the running program. Every principle below serves one of the
two. What both are for is seeing into a running program and replaying it, in the designer's words: "We focus on extreme
inspectability, traceability, and logging, as well as simulation testing. It's literally the entire point of why we're
doing this."

- **A program is inputs to outputs plus effects.** Files, network, clock, entropy, input, output, threads, processes and
  environment are effect tables in the context, R-200, R-224. A test swaps them for simulated ones, and a seeded run
  replays exactly. There is no mutable global state outside the per-thread context.
- **Inspectable throughout.** Live registries, call sites, statistics, spans, structured logs, gauges and simulated
  faults are part of a module from its first version. No port, simplification or optimization drops them.
- **Every primitive is first class.** Scopes, functions, types and values are all values, at file scope and in a body.
  Every file opens with its scope line, `scope job;`, as a Rust `mod` does, R-238.
- **A core that writes the rest.** The language gives a small set of mechanisms, R-267, and `std` writes `if`,
  `while`, `for`, `and` and `or`, options with `?`, results with `!`, ranges, iteration, arrays, slices, formatting and
  operators in nya over them, as any program can. The mechanisms are compile time execution and reflection, type
  construction, distinct types that make injection a type error, compile time literals, tags with their checks,
  attached functions and operators, operator patterns with block operands, shapes, and typed-tree macros, R-170, R-175,
  R-185, R-192, R-195, R-223, R-243 to R-252, R-255, R-268. A feature that one library could build from them stays out
  of the language. Where a library needs compiler support, the language adds the missing mechanism, never the
  library's feature. The language holds no domain: every domain is a library, `std` included.
- **Pragmatic and reality based.** Data and functions over it, never objects modelling a world. Data is plain structs,
  and functions transform batches of it. A function attached to a type, R-185, is a plain function its scope names
  `Type.name`, called with dot syntax. A slice or a struct of arrays is as natural a receiver as one value, R-186, so
  nothing pulls code toward one object at a time, and a struct of arrays is as easy to write as an array of structs.
- **Expressive, with full control.** No runtime, no garbage collector, one static executable wherever the platform
  allows, R-011. Memory is explicit: arenas, and resources a `#resource.Release` function frees, R-318.
- **One coherent ecosystem.** Builds, scripts, data files, shaders and tools are nya; no second language, no second
  build system. The build program watches its compilation through a message loop, as Jai's metaprogram does, R-260. The
  JIT runs any file as a script.
- **Every feature earns its place** by what it lets the compiler check or the programmer test. A convenience earns its
  place only when it has one meaning and the language server shows what it does. Function overloading by parameter or
  return types, operators included, R-186, R-192, and trailing default arguments evaluated at the call site, R-063, pass
  that gate under one rule: every use resolves to exactly one declaration, or it is a compile error, and an annotation
  picks.
- **The compiler checks syntax and meaning, running checks the rest.** The compiler checks only syntactic and semantic
  correctness: parsing, names, types, overload resolution, shapes and `requires` as type contracts, exhaustiveness, and
  what is decidable from constants, and stays fast. Every other class of bug, leaks, forgotten destroys, use after
  free, aliasing, wrong indices, wrong units, is found by asserts, the leak checker, simulation testing and fuzzing,
  where the project puts its power. Behaviour is checked by running it: deterministic simulation and fuzzing first,
  then property, metamorphic, API and unit tests. A `requires` clause is a run time check those tests drive, never a
  proof, so a known rare bug never blocks a build while its author works on something else, R-240.
- **Code that tools read exactly.** Code is trivial to unit test, simulate and fuzz, with few abstractions and one
  canonical way to write each thing.
- **Coherent as a whole.** Each idea has one shape, and the shapes agree with each other. The table under The model, in
  Compiler architecture, lists them; a feature fits a row or stays out.
- **The compiler follows the same principles.** It is very fast, data-oriented, deterministically simulation tested
  with seeds and injected faults, traced, fuzzed, and benchmarked against budgets, from its first query on. Its file
  reads, clock and thread pool sit behind one effect table, so a compile replays from a seed as a program run does.
- **Small and organized from day one.** Code shrinks by structure, never by dropping a feature or readability: fewer
  larger modules, one shared helper per job, wiring generated from one source, full names, no cryptic one-liners. Every
  file has one place in the layout and one job, there is no `util`, `misc` or `common` file, and tests mirror the source
  tree. The compiler holds itself to line budgets, Line budgets under Compiler architecture, in `COMPILER_SPEC.md`.

### Method: condensation

Every feature is an idea that already worked somewhere, taken in the one general form that subsumes the others:

| idea                                   | from                          | general form in nya                         |
| :------------------------------------- | :---------------------------- | :------------------------------------------ |
| files as values                        | Zig                           | modules and files are scopes                |
| compile time, module parameters        | Jai                           | generics are parameters, scopes take them   |
| sum types, functors, pattern matching  | ML                            | unions, parameterised scopes, `switch`      |
| library `Option`, `?`, proc macros     | Rust                          | option and result are library unions        |
| explicitly attached methods            | Go                            | attached functions, `Type.name`             |
| structural interfaces, inclusion       | Go, category theory           | structs used as shapes                      |
| induced structure                      | category theory               | equality and hashing are induced            |
| `context`, `#add_context`              | Jai                           | effects are context fields                  |

A new idea joins only where it replaces two existing ones or fills a gap they leave. The language grows by
generalising, and what is built on it today is the foundation of what comes later.

The language moves bug classes up the layer table of the nyangine language page. The style guides `l-style`,
`l-style-architecture` and `l-style-testing` say what it must support; where each of their rules lands was mapped on
2026-12-18 in the glyphs repository's `notes/2026-12-18-style-guides/RESEARCH.md`, and is folded into the requirements.

### Non-goals

- No objects, no inheritance, no virtual calls, and no state attached to a function.
- No proofs: no refinement types, no SMT solver, no ghost code, no loop invariant syntax, no per-function effect
  attributes such as `#total`, and no `ensures` keyword: an entry naming the return is a `requires` entry, R-319.
- No macOS or iOS target, no big-endian one, and none whose pointers are neither 32 nor 64 bits, R-012.
- No access control on fields: every field of a struct is visible where its layout is, all of it but an `@opaque`
  struct outside its own scope, R-133.
- No borrow checker, no lifetime tracking, and no compile time destroy, move or alias checks: the leak checker and
  simulation find those bugs.
- No garbage collector and no reference counting: memory is managed by hand, through arenas and resources released by
  their `#resource.Release` function, R-318.
- No exceptions: errors are values, R-035.
- No async, no coroutines, no green threads.
- No null pointer, R-254. Absence is `?T`, and `.none` is distinct from a zero-initialized value, except for `?*T`,
  where zero is the null address and costs nothing over `*T`.
- No implicit return: a function body returns only through `return`, R-050.
- No named arguments: a function with many knobs takes an options struct with defaults, R-063, R-117.
- No textual macros and no grammar beyond operators: new notation is an operator, a symbol or a pattern of words and
  block operands that parses without types, R-192, R-270, a typed-tree macro, R-255, or a compile time literal, R-195.
- No mutable global state outside the per-thread context, R-200.
- No package manager or registry: a package is a git repository an import names, which the first command that loads
  the import graph, the language server excepted, fetches under `vendor/`, or the per-user cache outside a
  repository, R-286.
- No dynamic linking of nya code: hot reload patches the running process instead.

### What success looks like

- A single file builds and runs from one command with no configuration.
- "One file, one PNG, compiled into one static executable, which shows that image in a screen": one `.nl` file, with no
  build program, holds the window, the shader and the embedded image, and SDL shows it.
- Every v1 target, `linux`, `windows`, `android`, `none` and `wasm64-web`, builds from every host with nothing
  installed but `nya`, and the result is one executable that needs
  nothing the operating system does not ship, R-011, a program that uses Steam excepted, R-405.
- Every feature is implemented with no textual macro, and with no allocation, call or deferred evaluation that the
  language server does not mark.
- The frontend reads over a million lines per second per core, R-014.
- An edit to a function body is rebuilt in under 8 ms and pending in the hot reload agent under 10 ms from save,
  swapped at its next safe point, R-016.
- A seeded simulation run of a program, and a seeded compile of the compiler, replay byte for byte.
- nyangine runs as nya: each ported module passes its ported tests, and its outputs per seed equal the C nyangine's,
  R-191.

# The language

The language holds scopes, types and functions, all values at compile time, and a small core of statements over
them, R-267. Every other feature is a library written in it: `if`, the loops, arrays, slices and formatting are
`language/core` code.

## Modules, scopes and packages

### Scopes and files

A scope is a compile time value holding declarations, made by the one keyword `scope`. A file is a scope, and its first
line states the scope's name, as a Rust `mod` does. A scope with parameters is a compile time function from them to a
scope. A package is a directory of such files, a git repository `nya build` clones from the import's path.

```nya
//! nya: a language built to be simulated.
scope overview;

const io := scope "std/io";

const variables_tour := fn() {
    const geometry := scope {
        pub const area := fn(width: f32, height: f32) -> f32 {
            return width * height;
        };
    };
    const .{ area } := geometry;
    let floor := area(4, 2.5);
    io.println(f"floor: {floor}");
};
```

```nya
// lib/ring.nl
scope ring(slots: u64 = 8) requires slots > 0;

@opaque
pub const Ring := struct { samples: f32[slots]; };

// an importer
const ring := scope "lib/ring"(.{ slots = 1024 });
```

```nya
// vendor/physics.ni, written by `nya bind physics.h`
scope physics;

@c_layout
pub const Body := struct { position: c_float[3] = .{}; velocity: c_float[3] = .{}; };
@c_import(.{ library = "physics" })
pub const physics_step: fn(body: ?*mut Body, seconds: c_float);
```

- [ ] **R-238** Scopes are first class, beside types and functions: a value of type `scope` at compile time, holding
      declarations. There is one keyword for every way to make one: `scope { ... }` declares one in place, wherever a
      constant may stand, a body included, `const geometry := scope { pub const area := fn(...) ... };`, `scope
      "std/io"` is a file's, and `scope "lib/ring"(.{ slots = 1024 })` is a file's with its parameters set. Every file's
      first line that is not a comment states its scope, as a Rust `mod` does, `scope job;`, or with parameters and what
      they must satisfy, `scope ring(slots: u64 = 8, profiling: b8 = false) requires slots > 0;`, R-240; only `//!`
      documentation and `//` comments stand above it, and a mark on the file's scope, `@single`, R-229, stands on the
      line after it. The file is that scope's body, as if written `const job := scope { ... };`. The stated name is any
      name, by convention the file's name without its extension. A `.ni` file opens with its scope line too, R-086. An
      `.nc` or `.ns` file is not a scope and has none, R-410, R-408. A missing line, or a declaration or mark above it,
      is a compile error whose fix inserts `scope <file name>;`, R-141. The stated name is the scope's own name in
      messages and in its directory's scope, R-021, while the constant that binds it is the importer's, and symbols keep
      the file's path, R-025. Parameters are set by a `.{ }` literal, an unset one taking its default as a struct field
      does, R-117, and they read as constants inside the file. Equal arguments give the same scope. A scope passes as a
      compile time argument, `s: scope`, and `meta.declarations(s)` walks it, giving what the calling site may name:
      every declaration, import constants included, when the call stands inside the scope or a scope nested in it, and
      only the `pub` ones elsewhere. `pub` exports a declaration from its scope; an unexported one is visible only
      inside the scope that declares it and the scopes nested in it. A scope that takes parameters is a function: `scope
      ring(slots: u64 = 8);` makes the file a compile time function from its parameters to a scope, `scope "lib/ring"(.{
      ... })` calls it, and equal arguments give the same scope by the rule that gives `Stack(u32, 8)` one type, R-071,
      a generic struct being a function to a type the same way. So the language holds two things, scopes of declarations
      and functions, and every parameterised or value-yielding form is the second. `.{ }` takes declarations out of any
      scope by name, `const .{ area } := geometry;`, R-212; there is no `using` and no form that takes them all, so
      every name in a file is traced to the line that brought it or to the prelude, R-258. The stated name binds nothing
      inside its own file, so `build.nl` opens with `scope build;` and still binds `const build := scope "std/build";`,
      and a file names its own scope with `meta.module()`, R-160. A stated name differing from the file's name is an
      error of the `std/check` check of R-246, not a warning, with a fix writing the file's name, so a search for the
      name finds the file.
- [x] **R-026** A file is a scope, R-238, and a path names it without the extension: `scope "std/io"` reads
      `lib/std/io.nl`. A module is a scope that is a file; the word means nothing else in the language. A package is a
      directory of files, a git repository under `vendor/`, R-286.
- [ ] **R-306** The name of every `.nl`, `.ni`, `.nc` and `.ns` file and of every directory holding one, in a project,
      its `vendor/` and the toolchain's `lib/`, is lowercase ASCII of `a-z`, `0-9`, `_`, `.` and `-`, the name of an
      `.nl` or `.ni` file before its extension and of a directory holding one being identifier-shaped,
      `[a-z_][a-z0-9_]*`, since it is the scope's stated name, R-238, while `.` and `-` stay for `.nc` and `.ns` files
      and C sources, with no scope line, and its path from the project root is at most 200 bytes. No file of the project
      or of a cloned dependency, R-286, C sources included, is one of Windows' reserved names, `con`, `prn`, `aux`,
      `nul`, `com1` to `com9` and `lpt1` to `lpt9`, with or without an extension (the part before a name's first `.` is
      compared, so `con.backup.nl` is refused), a directory included, or differs from another file's name only in case.
      So a repository that builds on Linux builds from a Windows clone. The loader refuses a file breaking a rule with
      an error naming it, whether or not an import reaches it, R-024, and `nya check` reports the same.
- [ ] ~~**R-020** A module is a directory.~~ Replaced 2026-12-18 by R-026: a module is a file.
- [ ] **R-086** A `.ni` file, a nya interface, holds declarations with a type and no value, the declaration form of
      R-210 and R-256, `const name: Type;`, but for two literals, the default of a struct's field, R-304, and the value
      of a constant, `const SDL_INIT_VIDEO: u32 = 32;`, and opens with its scope line, R-238. A `.ni` exists only where
      no `.nl` stands beside it: an interface to foreign code, as `nya bind` writes it, R-227, functions with
      `@c_import`, structs with `@c_layout`, constants and enums; and the interface of a library shipped as a binary and
      of the SDK, which `nya` generates. A hand-written `.ni` beside an `.nl` is a compile error: what a file provides
      is read from the file, R-256. Hand written imports need no `.ni`: they stand in any file, R-057. Such a constant
      always states its type: an integer, `-` allowed before it, for an integer type or one of R-304's, a finite float
      for a float type, `true` or `false`, a string for `*u8`, or `.NAME` of an enum the `.ni` declares. An expression,
      another constant's name, a call and a `.{ ... }` are errors at the value. A `.ni` holds no code, so nothing in it
      runs at compile time, R-077. An import's path names the stem, R-026, so `scope "vendor/c/physics"` reads the one
      file of `physics.nl` or `physics.ni` there, unique since a `.ni` never stands beside its `.nl`.

### Imports and the prelude

An import is a constant, so the importing file picks the name. A path resolves under the toolchain's `lib/`, which holds
all nya code that ships with the language, the project's `vendor/`, where every repository of the program is checked out
once, or the project root. Imports may cycle: two files may import and call each other, and only a value, type or
expansion that needs itself is an error. The graph holds only edges a file uses. One fixed prelude, `language/core`, is
in every file without an import and is the only name source a file does not write; `std` is imported.

```nya
scope game;

const .{ io, math, meta } := scope "std";
const parse := scope "codeberg.org/someone/thing/parse"; // vendor/codeberg.org/someone/thing/parse.nl
const engine := scope "github.com/someone/engine@v2.1.0"; // fetched at that tag by the first build
const job := scope "std/job";

// `Option`, `String` and `?` need no line: they are `language/core`'s.
const first_digit := fn(digits: String) -> ?u8 {
    return parse.digit_value(digits.first()?);
};

const main := fn() {
    const declaration_count := meta.declarations(engine).count;
    let pool := job.Pool.create(.{ workers = 32 });
    defer pool.destroy();
    let lives := first_digit("7 lives").or(0);
    io.println(f"{math.sqrt(2.0)}, {declaration_count} declarations, {lives} lives");
};
```

- [ ] **R-021** `scope "std/io"` names a file's scope: a path whose first segment is a folder of the toolchain's `lib/`,
      `scope "engine/window"` for `lib/engine/window.nl`, a binding of `lib/bindings/` by its name alone, `scope "sdl"`,
      R-403, a path whose first segment holds a dot under the project's `vendor/`, or outside a git repository in the
      per-user cache of R-286, any other path from the project root. A path may name a directory, `scope "std"`: its
      scope is its `index.nl` where it has one, and otherwise a scope holding the scope of each of its files under the
      name its first line states, R-238, two files stating one name being a compile error spanned at both stated names;
      where one of the two states a name other than its file's name, the duplicate and `std/check`'s mismatch error of
      R-238 are one cause, R-142, reported once, at that file's stated name. A subdirectory stands in its directory's
      scope under its directory's name, and a file and a subdirectory under one name are the same error as two files. So
      are two scopes a path's first segment could name: each folder of the toolchain's `lib/` but `bindings/` and each
      binding in that one stand beside the files and directories of the project's root as in one directory, so a project
      with its own `sdl.nl` or `engine.nl`, or an `sdl/` or `engine/` holding nya files, at its root does not compile,
      the error naming both places, whether or not anything imports either; one directory seen as both, as in a project
      whose root is `lib/` itself, is one scope. The compiler holds no list of these folders: it lists `lib/` once at
      its start and reads a file there only when a program imports it, so a new folder is a scope with no change to the
      compiler, and the language server completes, imports and finds its names as it does `std`'s. An import added later
      so never changes what a name means. A file further down, `src/sdl.nl` or `src/engine/world.nl`, has another path,
      and a git package's first segment holds a dot, R-286. The path in `scope "..."` is a string literal, so the import
      graph is read from syntax alone, R-024, except the edges into a generated scope, R-260, which resolve after the
      handler that adds it runs. A constant binds it, `const io := scope "std/io";`, so the name in the importing file
      is that file's choice like any other constant's, R-238. `const .{ io, math, meta } := scope "std";` binds several
      of a scope's declarations at once, a directory's modules or a file's symbols, each under its own name or, with
      `as`, a new one, `const .{ println as say } := scope "std/io";`, and nested, `const .{ io = .{ println } } :=
      scope "std";`, with the scope pattern of R-212, so a file's imports are one line. Each scope a name of such a
      pattern reaches through directories alone is imported as its own path would import it, `scope "std/io"` in the
      last one, with its operators and attachments, R-192, R-222; a scope that a file on the way binds is that file's
      import and no other's. A pattern or a path over a name, `const .{ io } := std;`, binds names and imports nothing.
- [ ] **R-286** A path whose first segment holds a dot names a git repository on any host git clones from over HTTPS:
      GitHub, GitLab with its subgroups, Codeberg, a self-hosted forge. The repository is everything before an `@` that
      names a tag or commit, `scope "gitlab.com/group/sub/engine@v2.1.0"`, and without one the shortest prefix of the
      host and two or more segments that git accepts as a remote, found once at the first clone,
      `scope "github.com/someone/engine"`. The rest of the path names a file or directory in it,
      `scope "github.com/someone/engine@v2.1.0/physics"`. An `@` names a tag or a full 40 hex digit commit hash, since
      git fetches only by full id; a branch is an error, since a branch moves, and a tag and a branch of one name
      resolve to the tag. Where `vendor/<host>/<path>` is missing, every command that loads the import graph but the
      language server, `build`, `run`, `check` and `test` among them, fetches it over HTTPS without asking; `nya lsp`
      never fetches and reports the missing repository at the import with a fix offering `nya build`, R-081. Inside a
      git repository the checkout is a git submodule of the root project, and the commit the submodule records is the
      truth, so the project's own commit pins every dependency: a tag resolves to a commit when the import is first
      fetched, and when the `@` and the recorded commit later disagree the build fails at the import naming both
      commits. Only `nya update <package>` moves a submodule to what its `@` names now, and changing the `@` text is an
      edit followed by `nya update`, R-001. A submodule `.gitmodules` lists but the clone lacks, a fresh clone without
      its submodules, is fetched at its recorded commit, the only network use of a pinned project. That build resolves
      the tag again, and where the tag has moved upstream it fails at the import naming both commits and saying so; a
      build with the submodule in place stays offline and does not notice. Outside a git repository, a single-file
      program among them, a git import is fetched into a per-user cache keyed by repository and commit, read-only, and
      an import there without a full commit hash warns that the program is unpinned. `nya` embeds its git client, R-001,
      so no system git is needed. The directory under `vendor/` never holds the `@` part: `@v2.1.0` picks the commit
      checked out there. A path without `@` takes the default branch's commit once, at the first fetch, and the
      submodule keeps that commit. A load with every repository in place never uses the network, and offline a missing
      one is a diagnostic naming the repository and the commit, never a partial build. Fetches go over HTTPS only,
      through the user's configured git credential helpers, and `nya` stores no credential; an SSH remote is an error
      saying to use HTTPS with a helper, and a refused login a diagnostic naming the host and the helper setup. `nya`
      honours git's `url.<base>.insteadOf`, so a project or a CI fetches every dependency from its own mirror, which
      keeps fresh clones alive when an upstream vanishes. Before v1 a git package carries no compatibility promise,
      R-293; an incompatible major is by convention another repository path or a subdirectory, `engine/v3`, which
      `std`'s documentation states and nothing enforces. The loader fetches before any compile time code runs, so
      compile time code stays without effects, R-078, and the fetch crosses the compiler's own effect table, so a
      compile with a simulated remote replays from its seed.
- [ ] **R-291** Every repository of a program is checked out once, at the root project's `vendor/<host>/<path>`, a
      submodule of the root; a package's own `vendor/` and `.gitmodules` are ignored, and its imports resolve against
      the root's. Where the root imports a repository itself, its `@`, or without one the commit its submodule records,
      holds for every import of that repository in the program, and a package naming another `@` gets a warning
      naming the import chain. Two packages naming different `@`s of a repository the root does not import is a
      compile error naming both import chains, whose fix inserts the root import, R-141; this is Cargo's `[patch]`
      and Go's main-module rule as an ordinary import, so no manifest appears. Only the root may import a git path
      without `@`, since only the root's submodule records the choice; a package's import without `@` is an error.
      The repository key is the host lowercased plus the path as the remote reports it after redirects, so
      `github.com/A/engine`, `github.com/a/engine` and a `.git` suffix name one repository, and an import with a
      spelling other than the key's warns. A redirect that only changes case or drops `.git` is such a spelling, never
      a rename, and the submodule records the key's URL. A renamed upstream, an HTTP redirect to a new path, is
      followed once, the submodule records the new URL, and a warning names the old import text. A package importing
      the root project back is an import cycle, R-024, through the root's own checkout, never a second clone.
- [ ] **R-292** A checkout writes the dependency's tree and runs nothing: no hook, no nested submodule of the
      dependency, R-291, and it refuses a symlink pointing outside the dependency's directory, a path holding `..`, a
      carriage return or a `.git` component, and two paths differing only by case, R-306, on every host, so a Windows
      developer and a Linux one see the same program. These are the conditions of git's clone-time code execution
      bugs, CVE-2024-32002 and CVE-2025-48384. A refused checkout is a diagnostic naming the path and the rule, and
      leaves nothing under `vendor/`. `gix` does the network part, a shallow fetch of one commit, and `nya` writes the
      working tree from the tree object, `.gitmodules` and the gitlink with its own small writer, since `gix` offers
      no submodule editing. v1 reads SHA-1 repositories only; a SHA-256 repository is a diagnostic saying so.
- [ ] **R-293** Before v1, `std` and nyangine are the only packages, in the toolchain's tree, and an external git
      package carries no compatibility promise, R-286. At v1 a root file may state one language edition number, the
      only version the language ever has, so a later breaking change has a name; its form is a dated decision at P11.
- [ ] **R-024** Imports may form cycles: two files may import each other and call back and forth, with no error and
      no warning, and the compiler reads the whole project before it orders anything. Only a real cycle is an error: a
      constant, a type or an expansion whose computation needs itself, which fails typing as a cycle of compile time
      dependencies, R-198, naming each declaration on it. An import of a generated scope, R-260, is an ordinary edge,
      resolved once the handler that adds the scope has run.
- [ ] **R-124** An import a module does not use is a compile error, so the import graph holds only real edges. An import
      used only for the free operators, foreign attachments, `@implicit` conversions, precedence groups or shape
      defaults it makes visible, R-192, R-222, R-279, R-269, R-223, counts as used. An import used only for the `@check`
      functions its scope declares, R-246, counts as used, and so does an import that is the closest candidate of a name
      that does not resolve in the module, the name R-141's certain fix writes, so a misspelt only use gives one
      diagnostic, at the use, R-142. Each unused name of a scope pattern, `const .{ a, b } := scope "x";` or a directory
      pattern, is this error at that name, with a `certain` fix deleting the name, or the whole line when no name of it
      is used.
- [ ] **R-258** Every file sees one fixed prelude without binding it, the scope `language/core`, as Rust's prelude: the
      control forms `if`, `if let`, `while`, `while let`, `for`, `unroll for`, `and`, `or`, `is`, `let ... else`,
      `assert`, `todo` and `with`, R-267, R-275; `not`, R-101, `tail`, R-390, `unreachable` and `unimplemented`, R-216;
      `void`, `noreturn`, R-060, R-115, `Option`, `Result`, `Branch := union(T: type, R: type) { proceed: T; stop: R;
      }`, `Order := enum u8 { less; equal; greater; }` with its values, `String`, `char`, R-108, `Array`, `Slice`,
      `Range`, `RangeInclusive`, `RangeFrom` and `RangeFull`, R-278, `SliceWalk`, `RangeInclusiveWalk` and `StringWalk`,
      what a `for` walks a slice, an inclusive range and a string with, and `OneOf`, R-120, R-277; C's number types,
      `c_char` to `c_longdouble`, R-304; `literal`, R-310; the shapes `Equatable`, `Ordered`, `Hashable`, `Fallible`,
      `Addable`, `Numeric`, `Integer`, `Signed`, `Unsigned`, `Float`, `IntegerLiteral`, `FloatLiteral`, `Vector`,
      `Enumeration`, `Structure`, `Sized(bytes)`, `Sendable`, `Formattable`, `Parseable`, `Defaultable` and `Plain`,
      R-223, R-237, R-331, while `Propagating` is `std/error`'s and `Serializable` `std/serde`'s; the shorthands `?T`,
      `T[N]` and `T[]`, the last naming `std/list`'s `DynamicArray` without an import; `f"..."`, R-281, and `widen`, the
      one implicit conversion, R-279; the scalar operators and the precedence groups, R-269; the tags `test`, `bench`,
      `invariant`, `traps`, `pure`, R-391, and `realtime`, R-433, and the scopes `tag`, `resource` and `program` of
      `#tag.Key`, `#resource.Release`, R-318, `#program.Startup` and `#program.Shutdown`, R-206, R-064, R-073, so a
      constant named `tag` is the shadowing error below, while a local may be named so; the attachments that give `?`,
      `!`, `..`, `..=`, indexing and `for`, R-036, R-059, R-236, R-278; the free `(_ in _)` over a slice, which requires
      `Equatable`, R-192; and the free `(_ |> _)` macro, R-218. `std` is imported: `std/list`, `std/bits`, `std/hash`,
      `std/random`, `std/slice`'s algorithms and the other data structures. The list is `language/core`'s `pub`
      declarations, the loader knowing only the path, `nya doc` documents it, and no library adds to it. What
      `language/core` imports costs a program nothing it does not use: an import in a file of `language/` or `std/` is
      loaded once a declaration that the program reaches there names it, and one whose scope declares free operators,
      foreign attachments, `@implicit` conversions or literal functions is loaded with the file that states it, until a
      dated entry narrows that, while each import of a project's own file is loaded, R-024. `Self` is no declaration: it
      names the member type inside a shape's attached declarations, R-223, and nowhere else. A constant that takes a
      prelude name, in a file scope or in a body, is the shadowing error of R-210, naming both, so a file reaches
      `std/bench` under another name, `const benchmark := scope "std/bench";`. A local may take one, `let tag :=
      token.tag;`, R-210, since the prelude grows with the language and holds common words. Any other name a file uses
      comes from a `const` line in it, R-238; the one exception is the free operators, foreign attachments, `@implicit`
      conversions and literal functions a scope declares, which the import of that scope brings into candidate sets,
      R-192, R-222, R-279, R-195, and that import counts as used, R-124.

### Visibility

`pub` is the one visibility mark, and it stands on declarations, never on fields. Layout is a contract wherever a struct
is exported; `@opaque`, R-133, exports the name alone.

```nya
scope inventory;

pub const Item := struct {
    name: String;
    weight: u32;
};

// Seen only inside `inventory` and the scopes nested in it.
const weight_limit := fn() -> u32 {
    return 40;
};

pub const Item.fits := fn(item: *Item) -> b8 {
    return item.weight <= weight_limit();
};
```

- [x] **R-022** A top level declaration stays inside its module unless marked `pub`, which exports it.
- [x] **R-028** Struct and union fields have no visibility. Every field of every struct is readable wherever the
      struct's layout is visible, all of it but an `@opaque` struct outside its declaring scope, R-133, and writable
      there wherever the struct is reached through something `mut`, R-047. A visibility word before a field or a
      variant, `pub`, `private`, `public` or `protected`, as in `private health: u32;`, is an error at that word, with
      a certain fix deleting it, R-141; several before one name are one error. The last three are names like any other
      where no name follows, `private: u32;`.
- [ ] ~~**R-023** A struct field marked `private` is visible only inside the declaring module.~~ Dropped, every field is
      public, R-028.

### Stable symbols

A symbol is derived from where a declaration stands and never from build order, so hot reload, DWARF and reflection
find the same name in every build. Every function's symbol carries its signature, as the comments below show, so adding
an overload renames nothing.

```nya
scope overview;

// overview.origin() -> f32x3
const origin := fn() -> f32x3 {
    return .{ 0, 0, 0 };
};

// overview.origin() -> overview.Transform
const origin := fn() -> Transform {
    return .{ position = origin() };
};

// The instance's symbol is overview.Stack(u32, 8).
const STACK_EMPTY := Stack(u32, 8).{};
```

- [ ] **R-025** Every function has a stable symbol, identical across builds, so a reloaded image resolves the same
      names: `<scope path>.<name>(<parameter types>) -> <return type>`, with `/` turned into `.`, the parameter types
      separated by `, `, `-> void` written out for a function returning nothing, and each type written as its own stable
      symbol, an anonymous struct, R-213, by its key of R-311 and never by its place. A type built of more than 256
      types writes each part that stands in it again by its number, `&3` for the third part written that is itself
      built of others, so no symbol doubles at each level of a tuple. The path of a file under `vendor/`
      is written `vendor:` and what follows `vendor/`, without an `@` part, `vendor:github.com.x.y.f() -> void`, so it
      never meets the symbol of a project's own `github/com/x/y`. Every function carries its signature, overloaded or
      not, R-186, so adding an overload renames nothing, and a changed signature is a changed symbol to hot reload,
      R-016. `meta.declaration(name)` returns every overload of the name, R-175. A generic instance's symbol writes its
      compile time arguments by their canonical encoding, R-289, as a hash when the encoding passes 64 bytes.
- [ ] **R-065** A generic instance's symbol appends its compile time arguments, and a function literal is named after
      the constant or the call that holds it, so both stay stable across builds too. A constant of a function's body has
      that function's symbol as its scope path, `main.outer(u32) -> u32.inner() -> u32`; of several with one
      name in one body, overloads and those of different blocks alike, each after the first has `#` and its place among
      them after its name, `inner#1` the second, in the order of their blocks and in each the order written. A literal
      that is a value at run time, R-263, has the name `fn` in the function around it, numbered alike,
      `main.outer(u32) -> u32.fn#1(u32) -> u32`.

## Declarations and blocks

Every declaration ends with `;`, so a file is a list of `const` lines. Brackets read without types: `()` holds
parameters, `[]` captures, indexes and writes array types. A block may list what it captures, which makes it movable
into a named function without a rewrite, and a labelled block is left early by name.

```nya
const Transform := struct {
    position: f32x3;
    rotation: f32x4 = .{ 0, 0, 0, 1 };
};

const health_of := fn(party: Slice(*Member), name: String) -> ?u32 {
    let member := party |> iter.find(fn[name](member) member.name == name)?;
    return member.health;
};
```

```nya
let mut total: u64 = 0;
let doubled := [items, mut total] {
    for item in items {
        total += item;
    }
    total * 2
};
```

- [x] **R-027** Every declaration ends with `;`, whatever its value: a number, a `struct`, a `union`, a `scope` or a
      function with its body, `const main := fn() { ... };`. Every statement ends with `;` except one that ends in a
      block: `switch`, `loop`, a labelled `block`, a bare or capture block, an `asm` block, `@trace`, a `defer` given a
      block, any operator whose pattern ends in `{_}`, R-268, and one whose trailing operand, as the `_` of `else _`, is
      given a block or a form that ends in one, so `if`, `if ... else`, `for`, `while`, `unroll for` and `with`. A `;`
      after such a statement is no empty statement, which nya has none of, but a parse error at that `;`, whose certain
      fix, R-141, deletes it. Struct fields are declarations and end with `;` too.
- [ ] **R-221** Brackets never depend on types: `()` holds parameters, compile time and run time alike, on a function,
      on `struct`, `union` and `distinct`, and on `defer`, R-056, and `[]` holds captures, so every function reads
      `fn[captures](parameters) -> Return`, each list left out when empty, R-050, except a block's, where `[]` lists no
      locals, R-066, and `fn[]` is still written `fn`. `[]` also indexes, the operator
      `(_[_])`, R-278, and writes the type postfixes `T[N]`, `T[_]` and `T[]`, R-277, operators too, and after
      `asm(...)` holds the operand list, R-241. A `[` after a space opens a capture list, never an index, R-270. `<` and
      `>` never bracket: they stand only in operator symbols, R-192. A space between a value and its index's `[` is an
      error at the `[`, a capture list with no block after it having no other reading, with a certain fix deleting the
      space, R-141.
- [ ] **R-066** A block may open with a capture list, `[items, mut total] { ... }`: inside it sees only the locals it
      lists, read-only unless marked `mut`, and constants, and a `mut` capture of a local not declared `let mut` is a
      compile error at the captured name, as `&mut` of it is, R-113, and its value is the value of its last expression,
      R-061. It is not a function: `return`, `!`, `?`, `break` and `continue` inside it act on the enclosing function
      and loop. A block without them moves out into a named function as a rename the language server offers, not a
      rewrite: each capture becomes a parameter, a `mut` one a `*mut`, so the function called with them computes what
      the block did. A bare block sees every enclosing local. An empty
      capture list, `[] { ... }`, is allowed on a block: it sees only constants, and moving it out gives a function
      without parameters.
- [x] **R-284** `block:name { ... }` is the core's labelled block, R-267: a block with a value, R-061, which
      `break name;` leaves from anywhere inside it, through nested blocks and loops but never out of a function, R-271.
      Its value is its last expression, so a labelled block used as a value ends in a bare value or in a `noreturn`
      statement, `break`, `return`, `continue` or a call returning `noreturn`, which needs no trailing value, as R-050's
      body does, and
      `break name value;` leaves it with that value; a block left by a bare `break name;` has the value `void`.
      `continue name` on a block is a compile error. `unroll for` puts each copy in one, so `continue` leaves the copy
      and `break` leaves them all, R-275. A core `loop` a `break` leaves has the value `void`, and one no `break` leaves
      is `noreturn`, R-060; `break name value;` leaves only a labelled block, and with a value on a loop or its label is
      a compile error, so a loop that yields a value stands in a `block:name` and breaks out of it. A core `loop` takes
      its label as `block:name` does, touching the word and before the `limit` clause, R-067,
      `loop:outer limit iterations N { ... }`; `loop:$label { ... }`, the label an operand of the operator, is legal
      inside a `quote` only and an error outside one. `break outer;` leaves that loop and `continue outer;` starts its
      next iteration, from anywhere inside it but never out of a function.

## Values and types

### Scalars and conversions

The scalars have fixed widths and no `int`. A conversion that keeps every value is implicit, and every other one is a
named library call. Overflow traps everywhere but in shaders, and floats compute the same in every CPU build.

```nya
let count: u32 = 3;
let ratio: f32 = 0.75;
let wide: u64 = count;
let small := convert.checked(u8, wide).or(0);
let rounded := convert.round_nearest(s32, ratio * 10);
let wrapped := small +% 250;
```

```nya
const Tile := struct {
    visible: b1;
    solid: b1;
    selected: b1;
    height: u8;
};

const solid_count := fn(walls: bits.BitSlice(*u64)) -> u64 {
    return bits.ones(walls) |> iter.count();
};
```

- [ ] **R-030** The integer scalars are `u8` to `u128` and `s8` to `s128`, the 128-bit ones by R-199, and the boolean
      `b8`, which is no integer: it has `==`, `!=`, `and`, `or` and `not`, no arithmetic, no order and no bitwise
      operators, `Equatable` and `Hashable` by value, as `b1` is, and its vectors `b8x2` to `b8x64` exist only as
      results of lane-wise comparisons, R-045, with `math.all` and `math.any` reading them. There is no `int` and no
      implicit conversion from an integer to `b8`.
- [ ] **R-043** `f32` and `f64` exist with the rules of R-042 and R-031.
- [ ] **R-031** Widening, a numeric conversion that keeps every value, is implicit, one case of `types.converts` that
      the prelude's `widen` applies, R-279: an integer to a float included where every value converts exactly, 8 and 16
      bit integers to `f32`, up to 32 bit to `f64`, a `b1` to `b8` and a `b8` to `b1`, which keeps every value of a
      boolean, R-115, R-239, the join of the two being `b8`. An unsigned integer widens to a strictly
      wider signed one, `u32` to `s64`, and nothing else crosses signedness, so `u32 < s64` compares as `s64` and
      `u64 < s64` is an error. The compiler holds only the operand join: it joins an operator's two operand types where
      each is one known type, into the one operand type the other widens to by this rule; where neither widens to the
      other the operator is an error, so `u16 * f32` is `f32` and `u32 * f32` an error. Vectors never widen, lane or
      count. The join runs before a `$T` of the operator binds, R-120, R-282, and the expected type does not reach
      through it, so `let t: u64 = a * b` over two `u32` multiplies as `u32`, then widens. An untyped literal is no
      widening: it takes its type by R-261, `s32` for an integer where nothing else decides. A call by name chooses by
      exact types and never joins, R-186; widening its arguments is the second tier of R-282. Beside this join only the
      inferred error union of R-253 and a bare `.none` arm, R-120, join types. Every other numeric conversion is a call
      into a library, `std/convert`, not the language, that names its check or its rounding: `convert.checked`,
      `convert.exact`, `convert.truncate`, `convert.round_nearest` and `convert.saturate`, each over the conversion
      intrinsics, R-247, `checked` testing the range and exactness first, so it never traps. `checked(T, x) -> ?T` is
      `.none` when the target cannot hold `x` exactly: out of range, a float with a fraction, a NaN or an infinity into
      an integer type, or a value a float type would round; `exact(T, x) -> T` traps with kind `overflow` in the same
      cases, the `convert` opcode; `truncate` from a float rounds toward zero, and between integers keeps the low bits;
      `round_nearest` rounds half to even. Integer to float conversions that may round are
      `convert.round_nearest(f32, x)`. From a float, `convert.truncate` and `convert.round_nearest` into an integer type
      trap with kind `overflow` on NaN, an infinity or a value the target cannot hold, and `convert.saturate` clamps to
      the target's range and maps NaN to zero, as Rust's `as` does, so `convert.truncate(s32, nan)` traps and
      `convert.saturate(s32, nan)` is `0`; no conversion lowers to LLVM's poison. A float type holds NaN and the
      infinities, so into one they pass, and a finite value past its range traps with kind `overflow`, as
      `convert.round_nearest(f16, 1.0e6)` does.
- [ ] **R-032** Integer overflow traps in every build mode, except in code a shader entry reaches, whose integer
      arithmetic wraps, R-095. Wrapping arithmetic is `language/core`'s, not the core's: the operators `+%`, `-%` and
      `*%`, R-116, attached over the wrapping intrinsics, R-247, as Zig's are, since hashes, random generators and
      checksums are all of them. The checked `math.add_checked`, `math.sub_checked` and `math.mul_checked` return
      `Result(T, union { overflow; })`, so `math.mul_checked(a, b)!` propagates in a function whose errors hold
      `overflow`, R-253, and arithmetic over input data reports instead of trapping, R-240, and the batch form
      `math.sum_wrap(values)`, so a loop that wants vector adds writes them where the checked loop stays scalar. Its
      signature is `math.sum_wrap(values: Slice(*$T)) -> T requires T: Integer`: it sums in `T`, wrapping as `+%` does,
      so its result type is the operand type, as `+%`'s is, and LLVM may vectorize it. `benches/runtime_release`
      compares a checked summing loop with its `math.sum_wrap` twin. Vector integer arithmetic is checked lane by lane:
      one trap of kind `overflow` for the whole vector names the first lane that overflowed, `lane <n>` in its message,
      while the line of the default handler keeps its form, R-121, and `+%`, `-%` and `*%` take vectors as the unchecked
      form.
- [ ] **R-042** Floating point has fixed semantics in every build and at compile time: no contraction, no fast math, and
      one `libm`, `std/math`'s, for the interpreter and every mode, never the host's, so a seed and a constant replay
      the same floats on every host. C compiled by `nya` follows the same rule, R-013. No LLVM module nya emits may fold
      a float call with the host's `libm`, R-294. Rounding is IEEE round to nearest even, subnormals are kept, with no
      flush to zero and no denormals-are-zero on any CPU target, and nya has no way to change the mode; R-259's control
      register assert enforces it after C calls. There is no contraction mark: `math.fma(a, b, c)` is always fused and
      correctly rounded, in software where the target lacks the instruction, and `math.mul_add_fast(a, b, c)` fuses only
      where the target has it, the one float call documented as outside the seed guarantee, R-332. NaN bits are
      unspecified except through `math.is_nan` and its kin, and arithmetic keeps whatever bits the hardware gives; every
      operation that exposes bits, `convert.bits`, serialization, `@serialized` writes, the simulation's state digest
      and the canonical encoding of R-289, writes every NaN as the canonical quiet NaN with a clear sign, since x86 and
      ARM, and wasm by specification, differ in the sign a new NaN gets, and the interpreter produces that NaN always,
      so a digest over state holding a NaN is the same on every host. Floats are never `Hashable`, R-110. No relaxed
      SIMD instruction is emitted on `wasm64-web`. `math.close(a, b, .{ absolute, relative })` and the `~=` over it
      compare within a relative and an absolute tolerance together, as Python's `isclose`, never one fixed epsilon;
      `math.close`'s defaults are `relative = 1e-6` and `absolute = 1e-9` for `f32`, `1e-12` and `1e-15` for `f64`. Each
      `std/math` function is correctly rounded or documents its error bound, and is tested against a reference at
      compile time and at run time on every target. Code a shader entry reaches follows the GPU target's float precision
      instead, R-095, the one exception.
- [ ] **R-239** `b1` is a boolean one bit wide. A struct's `b1` fields pack together into the bits of one integer, so a
      struct of thirty two switches is four bytes; `b1[N]` is a packed array, indexed by value, R-277, and a struct of
      arrays, R-170, stores a `b1` field as a bit column, so a pass over a million entities reads a flag from 125
      kilobytes. A `b1` has no address: `&` on one is a compile error, it is read and written by value, and a `*mut` to
      its struct writes it, R-047. So `Slice(*b1)` cannot exist, and a view of bits is `std/bits`'s `BitSlice(P)`, which
      says whether it writes as a slice does, `BitSlice(*u64)` or `BitSlice(*mut u64)` over its words, beside the set
      `BitSet`, each with its own index operators. A `BitSlice` is made by indexing with a range: `Array(b1, N)`
      attaches the range overload of `(_[_])` returning `bits.BitSlice(*u64)`, or `bits.BitSlice(*mut u64)` over a
      writable array, so `flags[..]` and `flags[2 .. 6]` are bit views, as slicing is indexing with a range, R-236,
      R-278. `std/bits` walks set bits a word at a time, `bits.ones(column)`, so a filter over a flag column skips 64
      entities a step. `b8` stays the boolean of parameters, returns and C, R-030. A `b1` widens to `b8` implicitly,
      R-031, so `if`, `and`, `or` and `not` read it, and a `b8` converts into a `b1` implicitly, R-115.

### Vectors and matrices

Vectors and matrices are scalars of the language, not library structs, so the backends lower them to SIMD and shaders
read them unchanged. One set of lane names covers positions and colors alike.

```nya
let velocity := f32x3.{ 3, 4, 0 };
let ground: f32x2 = velocity.xy;
let flipped := f32x3.{ ground.yx, velocity.z };
player.transform.position += .{ 0, 0, 1 };
let doubled := velocity * 2;
```

- [ ] **R-045** Vectors of every integer and float scalar are built in, from two lanes up to 512 bits, `u8x64`,
      `s16x32`, `u32x16`, `f32x16` and `f64x8` the widest of theirs. A three-lane vector is sized and aligned as four
      lanes, an `f32x3` taking 16 bytes as a GPU array element and a SIMD register do, and its fourth lane is zero on
      every store, so a struct holding one stays `Plain`, R-331; `T[3]` is the packed form, `f32[3]` the 12 bytes a C
      `float[3]` takes. GPU struct layout, std140 and std430 packing a scalar into a `vec3`'s tail, is the `@gpu.layout`
      mark's, R-092, never the CPU layout, and a field there with another in its tail is stored as its three lanes
      alone, as every store of three lanes in a shader is. A vector has the size of its lanes, three counted as four,
      and that size as its alignment, so `f32x8` is 32 bytes aligned 32. A program reads the size and the alignment as
      `meta.type_info(T).size` and `meta.type_info(T).alignment`, R-225. The square matrices `f32x2x2`, `f32x3x3` and
      `f32x4x4` and their `f64` twins are built in too, each `N` columns of the `N`-lane vector laid out one after
      another at the column's alignment, so `f32x3x3` is 48 bytes aligned 16, its fourth lanes zero on every store, and
      a matrix is `Plain`, R-331. Arithmetic is lane by lane under R-116's rules for the lane type: `+ - *` on every
      integer and float vector, `/` on float and unsigned vectors, a signed vector dividing through `math.div_truncate`
      and its siblings lane by lane, `%`, the bitwise operators and the shifts on unsigned vectors, a shift taking a
      vector of counts or one count of any unsigned type, each lane trapping as its scalar does and the trap naming the
      first failing lane, R-032. `b8` vectors have only `==`, `!=`, `math.all` and `math.any`, R-030, and `f16` vectors
      nothing, R-199. A matrix has `+` and `-` element-wise, `==` and `!=` over all elements giving one `b8`, as a
      vector's, R-110, and `*` by a matrix, a vector of its size or a scalar of its element type, and no `/`. A matrix
      literal lists its columns, `.{ c0, c1, c2, c3 }` of `f32x4` each for an `f32x4x4`, or its elements column by
      column, and `m[i]` is column `i`, a vector, trapping with kind `bounds` past the last, so `m[i][j]` is column `i`,
      row `j`. A vector with a scalar of its element type in any operator the vector type has applies the scalar to
      every lane: with the vector first it is an operator the vector type attaches, with the scalar first a free
      operator of the same symbol over the scalar and the vector, R-192. `==` and `!=` compare whole vectors and give
      one `b8`, R-110; a lane-wise comparison is a named call giving a vector of `b8`, `math.lanes_less(a, b)`. `*`
      between matrices is the matrix product. Vectors of up to four lanes and the `f32` matrices run on CPU and GPU
      alike. The lanes are named `x`, `y`, `z` and `w`, and any sequence of up to four names is a swizzle, a vector of
      those lanes in that order: `position.xz`, `color.xyz`, `normal.zyx`, `scale.xxx`. A swizzle that names no lane
      twice may be assigned, `position.xy = target;`. A vector or array literal takes vectors as well as scalars and
      lays their lanes out in order, `.{ position.xyz, 1 }`. Any vector indexes its lanes by any integer, `lanes[12]`,
      trapping with kind `bounds` past the last lane, R-278. A lane index, a single-lane swizzle and a matrix column,
      `m[i]` and `m[i][j]`, are places for assignment and compound assignment, `v[i] += d;`, `m[3][0] = tx;`, and have
      no address, as a `b1` has none, R-239: `&v[i]`, `&v.x` and `&m[i]` are compile errors. One set of names: no `rgba`
      or `stpq` aliases. Vectors and matrices meet neither literal shape, so `v * 2` takes the scalar overload. `m * v`
      with `m: f32x4x4` and `v: f32x4` is the column-major product, R-372, `v * m` the row-vector one. Each sum of a
      product adds its terms first to last, rounding every step and fusing none, so its bits are the same on every
      target.

### Pointers, slices and `mut`

`mut` is the one write mark: on a local it allows reassignment, on a pointer writes through it. A slice is the
`language/core` struct `Slice(P)`, a pointer and a count, bounds checked by its index operator. A `*T` read where a
value is wanted reads the value, and a `*mut T` passes where a `*T` is wanted. Writable arguments of one call that
overlap trap where checks are on, and a pointer may outlive the call it was passed to.

```nya
const values_sum := fn(values: Slice(*u32)) -> u64 {
    let mut total: u64 = 0;
    for value in values {
        total += value;
    }
    return total;
};

let mut fixed := u32[5].{ 5, 3, 9, 1, 7 };
for value in &mut fixed {
    *value *= 2;
}
let target := &mut player.health;
*target += 5;
let (low, high) := slice.split_at_mut(squares[..], 32);
```

- [ ] **R-047** `mut` marks what may be written, and nothing else does. A local declared `let mut name := value;` may be
      reassigned, any other may not. `mut` on a pointer says what the pointer may write: `*mut T` writes what it reaches
      and `*T` only reads it, and a slice carries its pointer's `mut`, R-277, so `Slice(*mut Entity)` is a slice whose
      entities may be written, and whether the slice itself may be reassigned is its local's `let mut`. A `*mut T`
      passes where a `*T` is wanted, R-283, never back, and a writing slice passes as a reading one the same way, by
      `types.subtype`, which emits no code, R-279. A signature says whether a function writes through its parameters;
      what it writes of the context, R-200, no signature shows. Types marked `@synchronizes`, R-250, are the one
      exception: their own scope's functions write through a shared pointer to synchronize. A write to a place no `mut`
      marks, a local, a parameter, a field reached through either, the pointee of a `*T` or an element of one, R-247,
      is one diagnostic code wherever it stands, R-140.
- [ ] ~~**R-039** A slice is a pointer to a run of elements with their count: `*[T]` reads them and `*mut [T]` writes
      them, R-047.~~ Dropped 2026-12-20: a slice is `language/core`'s struct `Slice(*T)` or `Slice(*mut T)`, bounds
      checked by its index operator in every mode, and the compiler knows no slice type; replaced by R-277, R-278,
      R-283.
- [ ] **R-087** The `*mut T` and `Slice(*mut T)` arguments of one call never overlap each other or another pointer or
      slice argument of the call; the compiler knows `Slice` here only as a language item, R-401. Overlap is of the byte
      ranges the pointers and slices themselves cover, not of anything reachable through them. The compiler rejects
      nothing: a call checks the ranges at run time and traps with kind `alias` where checks are on, an assert like a
      bounds check, R-121, and simulation and fuzzing drive it. The compiler's alias check of one call was dropped
      2026-12-19. The backend never puts LLVM's `noalias`, `nocapture` (`captures(none)`) or any other parameter
      attribute that implies an unaliased pointer on a nya pointer, in any mode, since `noalias` speaks of every other
      pointer, the context, globals and stored pointers included, not of the other arguments. Where the check is
      compiled in, the function gets one alias domain with a scope per `*mut T` and `Slice(*mut T)` argument: each
      access through an argument carries its scope as `!alias.scope` and the others' as `!noalias`, and the calls inside
      the function carry no metadata, so they may alias anything. That states exactly that the checked arguments do not
      overlap each other and nothing about the context or a pointer stored earlier, so `hit(&context.state.player)`
      stays correct when `hit` also writes `context.state`, and so does a callee reaching its argument's memory through
      a pointer kept in a struct, a list or the context. `*T` arguments get no scope against each other.
- [ ] ~~**R-088** A pointer or slice parameter does not escape: it is not stored in a field or a structure reached
      through another parameter, and it is not returned, except into memory that comes from the same arena as its
      target, which the signature names. Data kept past a call is kept as a `Handle`, R-187.~~ Dropped 2026-12-18: a
      pointer may be kept past a call. Arenas, handles, R-187, poisoned pages, R-188, simulation and fuzzing find one
      kept too long.
- [ ] **R-041** A struct marked `@link_sized` has no compile time size. Taking its size or indexing an array of it is an
      error. The error stands at the type argument, `Header` in `meta.size_of(Header)`, or at the indexing's `[`.
- [ ] **R-283** The pointer rule of the core, R-267: a `*T` or `*mut T` read where a `T` is wanted reads the value it
      points to, so in a `for` over a slice `total += value` adds the element and `best = value` copies it, while a
      write goes through `*`, `*value *= 2`. A `*mut T` passes where a `*T` is wanted by `types.subtype`, R-279, the
      one implicit narrowing of pointers, R-047, at every site of R-120, operator operands included, and an operator's
      `*mut T` and `*T` operands join as `*T`, as R-031 joins widths. Nothing converts a `*T` to a `*mut T`, and a `*$T`
      parameter binds a `*mut U` as `T = U` only where it cannot bind exactly, R-120. In resolution the read is first
      tier, R-186, R-282: an argument or operand of type `*T` or `*mut T` fits a parameter of type `T` exactly and joins
      as `T`, R-031, so `total += value` over a `u64` and a `*u32` joins `u64`, and a bare `$T` given one binds `T`'s
      pointee and reads it, R-120, while a parameter whose type is a pointer or holds one, `*$T`, `*mut $T` or
      `Slice(*$T)`, takes the pointer itself.
- [ ] **R-327** A pointer is an address plus a provenance: one arena push, one stack local, one constant, one handle
      slot, or `foreign` for a pointer `std/mmio`, `@c_import` or `meta.dangling` made. `meta.element` steps unchecked
      to any element, R-277, the result keeping the provenance; a load or store outside it, one past the end included,
      is illegal behaviour, R-325. `meta.same` compares addresses, R-110, at run time across any two pointers and at
      compile time within one provenance, across two a compile error, R-290.
      `meta.address_order(left: *$T, right: *T) -> Order` orders two pointers by address within one provenance; across
      two it is a compile error at compile time, R-290, and unspecified at run time, `less` or `greater` fixed for the
      run, never a trap. `meta.address(p) -> u64` exists at run time only; no `std` code hashes or orders by it, R-165.
      Accesses through a `foreign` pointer are never checked. An arena reset ends the lifetime of every push in it, a
      stack local's lifetime is its block, and a pointer into a worker's `temporary` arena ends with the worker, R-200.
      Two zero-sized values may share an address, and `meta.same` between them is unspecified, fixed per run.

### Enums, unions, tuples and patterns

A union is a sum type with an implicit tag, and its payload is reached only by a pattern. One pattern grammar serves
`switch`, `let`, `if let`, `while let`, `for` and `is`: `switch` is the core's one branch, with guards and let-chains,
and the others are `language/core` forms over it. A switch covers every value or ends in `case _`.

```nya
const Direction := enum u8 {
    north;
    east;
    south;
    west;
};

const Shape := union {
    circle: Circle;
    rectangle: Rectangle;
    triangle: struct { base: f32; height: f32; };
    point;
};

const Shape.kind_name := fn(shape: Shape) -> String {
    return switch shape {
        case .circle(.{ radius }) if radius < 1: "dot";
        case .circle(_): "circle";
        case .rectangle(.{ width, height }) if width == height: "square";
        case .rectangle(_), .triangle(_): "polygon";
        case .point: "point";
    };
};
```

```nya
const Expr := union {
    number: f64;
    negate: *Expr;
    add: struct { left: *Expr; right: *Expr; };
    multiply: struct { left: *Expr; right: *Expr; };
};

const score_grade := fn(score: u8) -> String {
    return switch score {
        case 0: "none";
        case 1 .. 5: "low";
        case 5 ..= SCORE_MAX: "high";
        case _: "out of range";
    };
};

switch &mut wheel {
    case .circle(circle): circle.radius *= 2;
    case _: {};
}
let (width, height) := wheel.bounds();
```

- [ ] **R-037** An `enum` may state its backing integer type, `enum u8 { ... }`. Without one it takes the smallest
      unsigned integer that holds its values, as a union's tag does, R-211. A closed enum lists every value it can hold.
      An `enum open u32` also holds values it does not name, and it states its type, as an enum marked `@serialized`,
      R-233, or `@c_layout` does. A value without `= n` is the previous value plus one, the first 0; values are
      non-negative unless the backing type is signed. A nominal union's tags number its variants from 0 in declaration
      order. `meta.enum_value(e)` gives an enum value's integer, and `E.from_value(n) -> ?E` the way back.
      `meta.values(E)` is a `Slice(*E)` of an enum's named values in declaration order, known while compiling. An enum
      is `Equatable` and `Hashable` by value and `Ordered` only where its scope attaches `compare`. An attachment named
      like a value or `from_value` is an error, as one named like a variant is, R-118, and so is a value named
      `from_value`.
- [ ] **R-211** `union { name: Payload; ... }` is a sum type: a value is exactly one of its variants, and the tag is
      implicit. A variant without payload is `name;`. A payload is any type, an anonymous `struct { ... }` included,
      R-213. `union u8 { ... }` states the tag's integer, otherwise the smallest that fits. `meta.Variant(U)` is the
      closed enum of the variant names, numbered in the order of the tags, `meta.variant(value)` the current one, for
      tables and serialization, never needed to read a payload. `?T`, `Result(T, E)` and every library union are
      ordinary unions of this kind, R-034, R-035.
- [ ] ~~**R-038** `union(kind: Kind)` names its tag field and a separate closed enum, and a field read is checked where
      control flow proves the tag.~~ Replaced by R-211 and R-212: the tag is implicit and a payload is reached only by
      a pattern.
- [ ] **R-215** A union takes parameters, R-051, so sum types are generic:
      `const Either := union(L: type, R: type) { left: L; right: R; };`. A union without variants, `noreturn` among
      them, R-060, is empty: a variant whose payload is empty cannot be built, needs no arm and is left out of the
      coverage check, except that behind a pointer an arm may take it, R-046, so `Result(T, noreturn)` cannot fail, and
      `!` on it is the value in any function, whatever that
      function returns. A `noreturn` residual needs no `from_residual`, since no value reaches it, so a `void` function,
      which has none, takes it.
- [ ] **R-214** A type may contain itself through a pointer or a slice,
      `const Expr := union { number: f64; add: struct { left: *Expr; right: *Expr; }; };`, and the nodes live in an
      arena, R-188, so a tree is freed with its arena and no pointer kind for ownership is needed. A type containing
      itself by value is an error naming the cycle. `meta.clone_deep(value: *$T, memory: *mut arena.Arena) -> Result(T,
      arena.OutOfMemory)` copies a tree into another arena, reading it through the pointer as a walk does, and fails as
      every push does when the arena is full, R-188.
- [ ] **R-213** `(A, B)` is a tuple: a product without names, compared structurally, so two tuples of the same types are
      one type. It is built `(a, b)`, read `.0`, `.1`, and destructured by pattern, `let (low, high) := bounds();`. A
      one-element tuple does not exist, and `()` is no type; `void` is the empty product. Binding by `const` is what
      makes a type nominal: a type written in place has no name and is structural. `struct { ... }` written in place, as
      the type of a field, a payload, a parameter, a result or a local, is an anonymous struct, built and destructured
      like any struct, and two are one type when their field names, their order and their types are equal; order counts
      because it fixes the layout, R-330. Everything else a field carries is part of the type's identity too, its
      default, R-117, its marks, such as `@align`, R-232, its tags, R-175, and its `///` lines, so reflection over one
      type gives one answer: `struct { width: u32 = 1; }` and `struct { width: u32; }` are two types, and structs whose
      fields carry none of it compare by names, order and types alone. So two functions returning `struct { width: u32;
      height: u32; }` return one type, a member writing it meets a shape's requirement that writes it, R-223, and the
      struct a `.{ ... }` literal makes as the argument of a `$T` parameter, R-102, is the same kind of type. One
      anonymous struct converts into another field by field, R-279. An anonymous struct never converts implicitly into a
      nominal one, nor a `const`-bound struct into an anonymous one, and a struct bound by a `const` stays nominal. A
      `struct { ... }` a function body builds as a value of type `type` is not written in place and keeps the key of
      R-071, so each generator makes its own type. An anonymous `union { ... }` is structural wherever it stands, R-253,
      its tag numbered in sorted name order; the trace handle of R-242, `std/error`'s `error.Trace`, is part of every
      anonymous union's layout, as error or not, read and written only through `meta.trace(value: *U) -> error.Trace`
      and `meta.trace_set(value: *mut U, trace: error.Trace)`, R-247. Each takes a union and requires
      `meta.is_structural(U)`, a compile time entry, R-082, so a call over a `const`-bound union, or over a type that is
      no union, is a compile error at the call. A union value a literal or a wrap builds holds `error.Trace`'s default,
      the empty trace, until a `!` or a widening wrap records a site. The handle is in the layout but no part of the
      union's value: `meta.variants`, `meta.type_info`'s fields, the induced shapes of R-237, the canonical encoding of
      R-289 and the digest of R-264 leave it out, so two `.full` errors are equal whatever their traces, and
      `meta.is_structural(U) -> b8` tells an anonymous type, a union, a struct or a tuple, from a `const`-bound one, so
      `Propagating`'s induced `propagated` records only where a handle is. A union bound by a `const`, `const Shape :=
      union { ... };`, is nominal, R-037: its tags number in declaration order and its attachments travel with it,
      R-222. As the error of a `Result` it lies in R-253's lattice by its variants as an anonymous one does, so
      `arena.OutOfMemory` converts into `union { full; out_of_memory; }` and into `error.Error` at a wrap site,
      re-tagged by variant name, R-279, and `Propagating` is induced over it, R-036. Such a union carries no trace
      handle: its induced `propagated` does nothing, and its trace starts at the first wrap site that converts it into
      an anonymous union or `error.Error`, which records that site, R-242.
- [ ] **R-212** A pattern matches a value's shape and binds names. The forms: a literal or a constant, a constant of an
      integer, `b8`, `char`, enum or `String` type, matched by value, a `String` by its bytes, R-111, any other constant
      being a compile error offering a guard, `case p if p == ORIGIN`, `a .. b` and `a ..= b` over integers and
      characters, `_`, a name that binds, `.variant`, which matches whatever the payload, and `.variant(pattern)`, `.{
      field = pattern, other, third as name }` over a struct, where a bare field name binds that field, `third as name`
      binds the field `third` under the new name `name`, and `..` stands for the fields not named, without which every
      field is named, the same `.{ }` over a scope, which names any subset of its declarations and takes no `..`, R-021,
      `(pattern, pattern)` over a tuple, and `name @ pattern`, which binds the whole value the pattern beside it
      matches, as in `case whole @ .ok(value): ...;`; an array or slice is taken apart by `slice.split_first(values) ->
      ?(*T, Slice(*T))`, R-372, never by a pattern, since `Array` and `Slice` are library types the pattern grammar does
      not know. No float literal, constant or range is a pattern: `case 0.0` is an error, since `-0.0` and NaN would
      make it ambiguous, and a float matches through a guard. `case p1, p2` takes either and binds only names both bind,
      each of one type in both, its mutability included, so `case .a(x), .b(x)` where one binds a `*T` and the other a
      `*mut T` is an error naming both. `case pattern if condition` adds a guard, R-276, ignored by the coverage check.
      Patterns stand in `for pattern in`, `switch`, `if let pattern := value { } else { }`, `while let`, `let pattern :=
      value;` for a pattern that cannot fail, and `let pattern := value else { ... };` whose `else` ends its path; a
      `let ... else` value ends in `}` only inside parentheses, R-270, and its `else` block splices as any block operand
      does, R-268, so a `continue`, `break` or `return` in it acts on the enclosing loop or function. A pattern that
      takes every value is an error in `if let`, `while let` and `let ... else`, at the pattern, since the test would
      always pass: `if let x := optional` has the `certain` fix `.some(x)` over an option, and over any other value the
      help is a plain `let`. `value is pattern` is a `b8` test that binds nothing. `if let`, `while let`, `let ... else`
      and `is` are `language/core` templates over `switch`, R-275, and a pattern operand is parsed as an expression that
      admits pattern forms, read as a pattern once resolved, R-270. Matching through a pointer binds pointers of the
      same mutability, and a payload that is a pointer binds as itself, never as a pointer to a pointer: `switch &mut
      shape { case .circle(c): c.radius *= 2; }`, and a pattern looks through a `*T` payload, so nested patterns walk a
      tree. It looks through one pointer at a time, so only `_` and a name match a pointer to a pointer, and no name
      binds a `b1` behind a pointer, which has no address, R-239; `true` and `false` match it. Reading a union field by
      name, `shape.circle`, does not exist. Destructuring by name has this one shape, `.{ }`, for a struct and for any
      scope alike, R-021, R-238, and a tuple destructures by position, `(a, b)`, R-213. In every such pattern `as` alone
      gives a new name, the field on its left and the name on its right as in `const .{ println as say } := scope
      "std/io";`, `let .{ width as w, height as h } := size;` and `case .circle(.{ radius as r })`, and `=` matches what
      is inside the field with another pattern: `.{ io = .{ println } }`, `.{ x = 3 }`, `.{ state = .open(name) }`, `.{
      ends = (first, last) }`, `.{ width = _ }`, or a constant's value, `.{ width = LIMIT }`. So a plain name after `=`
      that names no constant the pattern sees, and in a `const` pattern, which cannot fail, any plain name, is an error
      whose `certain` fix writes `as`, R-141, `suggested` where the name is a compile time parameter's or an `unroll
      for`'s, since its value may be meant and only a constant's is matched. After `as` stands one name. `width as _` is
      an error whose `certain` fix writes `width = _`, since `_` is no name, and `width as width` and `width = width`
      are errors whose `certain` fix writes `width`. No mark stands after `as`: a `let mut` makes every name its pattern
      binds mutable, `let mut .{ width as w } := size;`. A field is renamed with `as` or taken apart with `=`, and `name
      @` before the inner pattern gives both, `.{ state = whole @ .open(name) }`. `name @ pattern` stands wherever a
      pattern does, matches exactly what its pattern matches, so coverage is that pattern's, and binds the name as a
      plain name in its place would: a copy of the value, or a pointer when the match goes through one. It takes one
      pattern and ends at a `,`, so each of several patterns writes its own, `case whole @ .a(x), whole @ .b(x)`; over a
      bare name or `_` it is an error whose `certain` fix writes the one name; and `is`, which binds nothing, refuses
      it. A mark, `@c_import`, has no space after its `@`, and none stands in a pattern, so an `@` behind a pattern's
      name is the whole's with or without a space, and `nya format` writes one on each side. A literal builds and binds
      nothing, so `.{ width = w }` there is the field `width` with the value `w`, R-102, and an `as` or an `@` in one is
      an error.
      `a .. b` and `a ..= b` over integer and character constants are pattern forms of the language, never calls of `(_
      .. _)` or `(_ ..= _)`, which build range values outside patterns, R-236. A library type matches a range only
      through a guard, `case n if n in span`. A rest `..` where a pattern refuses it is an error at that `..`.
- [ ] **R-046** `switch value { case <pattern>: <body>; }`, R-212, with no fallthrough and no arrow. A `:` stands behind
      the pattern, or behind its guard, and a `;` ends the arm. The body is one expression or statement, `case .north:
      .east;` and `case .none: break;`, or a block, `case .push(message): { ... };`, and an arm that does nothing is
      `case _: {};`. That `;` ends the arm and drops no value: `case 0: "none";` gives `"none"`, and a block gives its
      last expression, R-061. A missing `:` or `;` is one error whose `certain` fix writes it, R-141. The arms are tried
      in order. A switch over a closed enum, a union or a `b8` covers every value, which the compiler checks through
      nested patterns, and an arm no value can reach is an error. A switch over an open enum, an integer, a `char` or a
      `String` ends in exactly one arm that takes every value and has no guard, `case _: { ... };` or a bare name, `case
      other: use(other);`. There is no `default`. Such an arm that the other arms leave unreachable over such a type is
      required and never an error. `switch` is core, R-267, and an expression, R-061. The coverage check counts the
      matrix rows it visits against a fixed budget of 10,000,000 rows, rustc's default pattern complexity limit, the
      constant `ROWS_MAX` of `crates/frontend/src/check/coverage.rs`, and a `switch` past it, as a generated table may
      be, is an error at the `switch`, "`switch` needs more than 10000000 coverage rows". Coverage and reachability are
      judged once at the definition, `noreturn` payloads left out, R-215, so an arm that is dead for one instance of a
      generic body, the error arm of a `Result(T, E)` with `E = noreturn`, is never an error, and in a copy checked per
      instance, R-084, an unreachable arm never errors. A variant with an empty payload is unreachable only in a
      `switch` on the value itself. Behind a pointer, wherever it comes from and however deep the variant lies there,
      its arm may be written and is never required, since memory from C may hold what the program never builds. A
      `switch` that such a value reaches without an arm for it traps with kind `tag`, R-121, in every build, and so does
      a pattern that reads the payload, which has no bytes: `_` and a name take it. A value no arm covers is one error
      at the `switch`, its primary span the `switch` keyword, naming the first such value as a pattern, `_` for what
      stands behind a pointer inside it and for what is left once its text passes 400 bytes, and each arm no value
      reaches is one error, its primary span that arm's `case`. Values are ordered as the check walks them: `false`
      before `true`, an enum's values, a union's variants and a struct's fields in declaration order, an integer's
      values ascending, a tuple's or a struct's parts lexicographically with the first part slowest; of a `char`, a
      `String` or an open enum only the values a pattern names count, ascending by code point or by bytes, or in
      declaration order, and after them one value none names, which the pattern writes `_`, as it writes a type
      parameter's value: `.text(_)` for a `.text(String)` that only `.text("a")` covers.
- [ ] **R-276** A `switch` arm's guard is conditions and `let pattern := value` entries joined by `and`, bound left to
      right, so an entry reads the names of the ones before it:
      `case .some(entry) if let .some(port) := entry.port and port > 1024: { ... };`. That `and` is a word of the core
      `switch`'s guard grammar, never the `(_ and _)` template, R-275, which the guard's conditions may still use
      inside parentheses. The `language/core` forms lower onto it: `if let .some(port) := found and port > 1024 { ... }`
      is one arm with a guard, as Rust's let-chains are. The entries of an `if`'s or a `while`'s condition stand in any
      order, as `if ready and let .some(port) := found { ... }`, and run left to right up to the first that fails, so
      a condition that fails leaves the value of a later `let` unevaluated. A name a `let` binds is seen by the
      entries after it and by the body, never by the `else`. A `let` is a whole entry: under an `or` or a `not` its
      names could be unbound, so either over it is an error, and an `or` in an entry beside it stands in parentheses.
      Where a condition comes first, the `switch` reads it, `case true` with the rest as its guard, and the `else`
      stands once, in the arm `case _`. The value after `:=` ends at a top-level `and`, its operand's
      precedence group lying above `and`, R-269, and `|>` binds tighter than `and`, so
      `if let .some(m) := xs |> iter.first() { ... }` matches the pipe's result. `if let true := (a and b)` matches on
      an `and` only in parentheses, and a top-level `or` after the value is a compile error that offers them. A guard
      is ignored by the coverage check, R-046, and an arm a form generates never warns, R-272. The guard of an arm with
      several patterns is asked once, with the names the first pattern that matches binds. A guard that writes what the
      `switch` matches through a pointer leaves the new value to the arms after it, and a value none of them takes traps
      `tag`.

## The core written as library

### Option, Result and early return

`?T`, `Result(T, E)`, `!` and `?` are `language/core` code; the language adds only the early return of a postfix
operator whose result is a `Branch`. A program's own type propagates the same way. A function's errors are an anonymous
union it lists in full.

```nya
pub const Option := union(T: type) {
    @implicit some: T;
    none;
};

pub const type.(?_) := fn(T: type) -> type {
    return Option(T);
};

pub const Option.(_?) := fn(option: Option($T)) -> Branch(T, void) {
    return switch option {
        case .some(value): .proceed(value);
        case .none: .stop(.{});
    };
};

const number_parse := fn(digits: String) -> Result(u32, union { empty; not_a_digit: u8; }) {
    if digits.count == 0 {
        return .error(.empty);
    }
    let mut total: u32 = 0;
    for byte in digits.bytes() {
        let .some(digit) := digit_value(byte) else {
            return .error(.not_a_digit(byte));
        };
        total = total * 10 + digit;
    }
    return total;
};
```

```nya
const Validated := union(T: type) {
    @implicit valid: T;
    invalid: String;
};

const Validated.(_!) := fn(checked: Validated($T)) -> Branch(T, String) {
    return switch checked {
        case .valid(value): .proceed(value);
        case .invalid(reason): .stop(reason);
    };
};

const Validated.from_residual := fn(reason: String) -> Validated($T) {
    return .invalid(reason);
};

const ages_sum := fn(first: u32, second: u32) -> Validated(u32) {
    return age_check(first)! + age_check(second)!;
};
```

- [ ] **R-236** What other languages build in, `std` writes in the language itself, so a program can write the same:
      option, result, ranges, iterators, formatting, `if`, the loops, `and`, `or`, arrays, slices and the operators over
      them are library code, and the language holds only its core, R-267, and the language items they use, R-401. The
      early return of a postfix operator returning a `Branch`, R-036, calls `from_residual`, an associated function,
      R-185, of the enclosing function's return type, resolved over the residual's type like any overloaded call, R-186:
      a type attaches one overload per residual it accepts, or one generic in `$R` that states what `R` must be.
      `@implicit` on a variant gives the wrap of R-120. `?T` is a prefix operator on types,
      `pub const type.(?_) := fn(T: type) -> type { return Option(T); };`, one of the type shorthands, beside `T[N]` (or
      `T[_]`) and `T[]`, R-277; a result is written `Result(T, E)`, R-035. `a .. b` is `language/core`'s generic `(_ ..
      _)` over every `Addable` type, the numbers and the vectors, returning `Range(T)`, and `a ..= b` its `(_ ..= _)`,
      returning `RangeInclusive(T)`, so `0 ..= 255` over `u8` is a value, and `random.within(4 ..= 12)` and
      `math.clamp(x, 0 ..= 1)` take one as their bounds; indexing over a range requires `Integer`, and `walk` `Integer`
      or, for `..=`, `char`, R-108, R-278. `for` takes any type that attaches `walk`, and `|>` any call, R-194, R-218,
      R-275. A program's own `Validated(T)` or `Parsed(T)` thus reads and propagates exactly as `?T` and `Result(T, E)`
      do.
- [ ] **R-034** A library, `language/core`, not the language: `?T` is `Option(T)`, the union
      `union { @implicit some: T; none; }`, R-211. The shorthand is the prefix type operator `(?_)` that `language/core`
      declares, R-236. It is built from a `T` wherever a `?T` is expected, R-120, or as `.none`, which is written out
      every time, and read by pattern, R-212. `some` stands first and has tag 0, so `.none` is never a zero value,
      except over a pointer, where it is the null address, R-266. `x.or(default)` returns the payload or the default,
      and on a `Result(T, E)` it drops the error. The default is evaluated before the call, so a `noreturn` default is a
      compile error whose fix writes `let .some(v) := x else { ... };`, the lazy form, and a `std/check` check, R-246,
      warns when the default is a call that is not constant, a call being constant when it and its arguments read only
      constants and compile time parameters, the rule by which R-121 decides a check while compiling, so
      `port.or(fallback(seed))` with a run-time `seed` warns and `port.or(fallback(4))` does not; there is no `or_else`.
      `nya fix` rewrites `if let .some(v) := x { v } else { d }` to `x.or(d)`, a fix the library registers, R-246: its
      check reports the `if` as a warning carrying the certain edit, so `nya check` lists it and `nya fix` applies it. A
      `?` stands only in a function whose return type accepts a `void` residual, `?T` or a type attaching
      `from_residual` over `void`; `language/core` attaches `Option.from_residual(residual: void) -> ?$T`, `.none`. That
      it needs nothing more is the acceptance test of R-120, R-211, R-236 and R-246. A `?` in a function returning
      `Result(T, E)` is a compile error whose help writes `x.or_error(.missing)!`, `or_error` being `Option`'s attached
      function to a `Result`.
- [x] **R-035** A library, `language/core`, not the language: `Result(T, E)` is the union
      `union { @implicit value: T; error: E; }`, R-211, read by pattern like every union. `language/core` attaches
      `Result.from_residual(residual: $E) -> Result($T, E)`, `.error(residual)`, which the wrap site widens into the
      caller's union, R-253. It has no type shorthand: `T ! E` does not exist, so `!` is only the postfix unwrap, R-036.
      A function returning `Result(void, E)` returns `.value(.{})` when it reaches the end of its body, by the
      `@implicit` rule of R-120. That it needs nothing more is the acceptance test of R-120 and R-211.
- [ ] **R-036** A postfix `!` or `?` is a postfix operator `std` attaches, R-192: `pub const Option.(_?) := fn(option:
      Option($T)) -> Branch(T, void) { ... };`. It joins no precedence group, so it binds as tightly as a call or a
      field, R-269, and chains, `source.read_all(memory)!.count`. The language holds only what a function cannot do
      itself, the early return: a postfix operator whose result is a `Branch` continues with the value on `.proceed(v)`,
      and on `.stop(r)` returns `from_residual(r)` of the enclosing function's return type, which must accept that
      residual, R-236. `language/core`'s `!` is `pub const Result.(_!) := fn(result: Result($T, $E), site: meta.Location
      = meta.caller()) -> Branch(T, E)`, R-063, with `requires E: Propagating`. On `.error(failure)` it copies the error
      into a `let mut` local, calls `propagated(&mut copy, site)` on it and stops with the copy. `Propagating`, of
      `std/error`, is the shape of `propagated: fn(error: *mut Self, site: meta.Location)`; every error union, R-253,
      `error.Error` and `noreturn` are members, so the ring of R-242 records each `!` a failure passes. `Result`'s
      `(_?)` drops the error and stops with a `void` residual, so in a function returning `?T` it returns `.none`,
      R-034. A failure is passed on with `!` or `?`, never by a block that only returns it. A program's own type
      attaches its own `(_!)` and propagates the same way. At compile time, in a constant's initializer, a `!` or `?` on
      a failure fails the build with its trace. The language server marks every early return with an inlay hint, R-437.
      The backend keeps the proceeding path hot and moves the stopping path out of line, which a test finds by the tag
      that path writes. A `Result` whose error is neither a union, `error.Error` nor `noreturn` takes no `!`, an error
      at the `!` naming the type, since only those lie in R-253's lattice.
- [ ] **R-253** A function lists exactly the errors it can return: in
      `Result(T, union { not_found: String; denied; parse: Span; })` the error is an anonymous error union, its variants
      named and each with an optional payload, R-211. Such unions are structural: two with the same variants are one
      type, whatever order they list them in, and the tag numbers the variants in sorted name order, so
      `union { b; a; }` and `union { a; b; }` have one layout; and one converts implicitly to any union holding all of
      its variants with the same payloads, the `errors_widen` case of `types.converts`, at every wrap site of R-120,
      R-279. Error types form a lattice: a union lies below every union holding all its variants with the same payloads,
      and every error type lies below `error.Error`, the top. A `!` needs the callee's error to lie below the caller's,
      and in a function whose error union lacks a variant the callee can return it is a compile error naming the
      variant, so a caller either handles it in a `switch` or lists it; a callee failing with `error.Error` under a
      caller returning a union listed in full is the same error. `from_residual` over the caller's own error type is the
      one conversion, done at the wrap site, so no `std` code widens a union by hand. A `switch` over an error union
      names every variant: `case _` over one is an error at the `case`, so a new variant makes each switch decide, while
      an arm `.error(failure)` over a `Result` still binds the whole union. A function that is not `pub` may write
      `Result(T, _)`, and the compiler infers the join of
      everything its body returns, an `error.Error` among them making it `error.Error`, and one variant name with two
      payload types an error naming both; a `pub` function spells its union out, so a module's errors are a contract,
      and a function on a call cycle, R-054, writes its union too, the error offering the inferred one. An anonymous
      error union carries the trace of R-242 beside its payload, R-213, and any error union converts to `error.Error`,
      for code that only reports, so a function returning `error.Error` may build `.error(.box_missing)` directly, and
      `error.create(.name, message)` builds an `error.Error` with a static name and a message, for code that reports
      without declaring a union. `error.Error` holds the variant's static `name`, its `message`, the payload rendered as
      text into the trace ring at the conversion, so no view into a frame's memory outlives a `defer` that frees it, the
      trace handle, and the `exit_code` of the failing variant's payload type, 1 where the variant has no payload or its
      payload attaches none, R-178, R-242; a `main` returning a union listed in full directly keeps its payload's views,
      and a view a `defer` frees dangles there. An arm `.error(failure)` binds the whole union and covers every variant.
      A function value's type and a generic or field type write the union in full,
      `fn(Hero) -> Result(void, union { focus_short; })`; `_` stands only in a declared function's own signature.
- [ ] **R-267** The compiler holds only what nya cannot write itself: declarations and scopes; structs, unions,
      pointers, functions, generics and shapes; calls, `let`, assignment and `return`; places, named by `&`, `*`, field
      access and `meta.element`, with the pointer read of R-283; blocks with a value, the labelled block of R-284,
      capture blocks, R-066, and `defer`, R-056; one branch, `switch`, with guards and let-chains, R-046, R-276; one
      loop, `loop`, with its label, R-284, its `limit`, R-067, and labelled `break` and `continue`; `asm`, R-241; the
      `meta` primitives, `meta.hole`, `meta.trap`, `meta.check` and `meta.tail_call` among them, `quote` and macros,
      R-255; and operators whose operands are lazy or eager, R-268. Everything else is `language/core` code over it, in
      every file without an import, R-258: `if`, `if let`, `while`, `while let`, `for`, `unroll for`, `and`, `or`, `is`
      and `let ... else` over `switch` and `loop`, R-275; `assert` over `meta.check` and the typed tree of its operand,
      R-255, so a failed comparison prints both operands and their source text, `with` over `defer`, `todo` over
      `meta.hole`, R-216, `tail` over `meta.tail_call`, R-390; `Option`, `Result`, `?`, `!` and `|>`, R-036, R-218;
      ranges, indexing, `Array`, `Slice`, the type shorthands and the precedence groups, R-269, R-277, R-278; and
      `f"..."`, R-281. A feature joins the core only when no `std` code can write it, and a core keyword is reserved,
      R-270. R-400 says where each feature lives, and R-401 lists what the compiler finds in `std`.

### The core and std

Where each feature lives, in one table: a mechanism of the compiler, or `std` code over one.

- [ ] **R-400** The language is ten mechanisms, and everything else is `std` code over them. The table below says where
      each feature lives; a feature not in it is `std`. A `std` addition needs no new row, R-267; a new row is a
      language decision. The operand join, R-031, R-282, stays core though `std` could declare `(_ + _)` over `$A` and
      `$B` with a result of `types.join(A, B)`: it runs per node in pass one, keeps resolution at O(n * k^2) without
      generic instances per mixed operator, and is what P2's brute-force differential checks locally.

| mechanism         | holds                                                                                            | `std` written over it                                                                                      |
| :---------------- | :----------------------------------------------------------------------------------------------- | :--------------------------------------------------------------------------------------------------------- |
| syntax            | tokens, number token, prefixed literals, fixity, forms, precedence data                         | the precedence groups, every `name"text"` macro, `f"..."`                                                  |
| scopes and names  | files, imports, `pub`, `.ni`, prelude injection                                                  | `language/core` as the prelude                                                                             |
| types and layout  | scalars, `distinct`, struct, union, enum, pointers, tuples, vectors, matrices, generics, layout, niches | `void`, `noreturn`, `Option`, `Result`, `Array`, `Slice`, `String`, `std/index`, `std/handle`, `std/persistent` |
| control and places | `let`, `return`, blocks, `defer`, `switch`, `loop`, places, a postfix `Branch`'s early return, R-036, `meta.tail_call`, `meta.trap`, `meta.check`, `meta.hole` | `if`, `if let`, `while`, `while let`, `for`, `and`, `or`, `is`, `let ... else`, `with`, `tail`, `assert`, `?`, `!` |
| resolution        | overloads, attachments, shapes, `requires`, untyped literals and the operand join, R-031, `@implicit`, error unions | operators, `widen`, `types.converts`, `types.subtype`, `std/types`                                         |
| compile time      | `const`, the interpreter, encoding, native macros                                                | `build.nl`, `std/build`                                                                                    |
| reflection        | the `meta` primitives, declared `@intrinsic` in `std/meta`                                       | `meta.Field`, derives, `std/serde`, `std/cli`                                                              |
| expansion         | macros, templates, hygiene, origins                                                              | `todo`, `\|>`, `std/template`, `std/html`                                                                  |
| annotations       | `@` marks, `#` tags, `@check`, `@lang`, the message loop                                         | `std/test`, `std/bench`, `std/check`, `#pure`                                                              |
| lowering          | `@intrinsic`, `asm`, C ABI, context convention, R-259's instrumentation                          | `std/atomic`, `std/thread`, `std/sim`, `std/arena`, `std/fuzz`, `std/crash`                                |

### Testing hooks

Tests, benchmarks, fuzzing, logs and traces are `std` code. The compiler contributes a fixed list of hooks, and nothing
else in them needs it.

```nya
#test
const damage_saturates_at_zero := fn() {
    let mut rat := Entity.{ transform = .{ position = .{ 0, 0, 0 } }, health = 5, name = "rat" };
    rat.damage(30);
    assert rat.health == 0;
};

// The prelude's tag holds the name `bench`, so the scope binds under another, R-258.
const benchmark := scope "std/bench";

#bench
const damage_batch := fn(run: *mut benchmark.Run) {
    let mut crowd := ROSTER;
    for _ in run.iterations() {
        crowd[..].damage(1);
        benchmark.keep(crowd[0].health);
    }
};
```

- [ ] **R-259** Testing and observability are library code over a short list of compiler hooks, and nothing else in them
      needs the compiler: the spans of R-134; every allocation and every `!` handing its call site through
      `meta.caller()`, R-063, in measuring builds, so arenas count live bytes per call site, R-188; edge counters and
      the operands of every comparison in `fuzz`, R-166; `std/bench`'s `keep(value)`, which the optimizer may not
      remove, R-167; `#test`, `#bench`, `#invariant` and any program's own tags collected by reflection, R-175; the
      crash capture's registers, stacks and rings, R-208; DWARF for ahead of time code and, for JIT code, a jitdump file
      and the GDB JIT interface, registered in one batch per patch revision, so `perf`, flame graphs and debuggers see
      hot reloaded functions, R-162; and in `test` and `fuzz` builds, so a seeded run replays exactly, R-224, every load
      and store that may reach shared memory instrumented for the race detector, R-297, and every `@c_import` call
      followed by an assert that the floating point control register is unchanged, a trap of kind `assert` naming the C
      function, since a C library that sets flush-to-zero breaks every seed after it; and in `debug`, `test` and `fuzz`,
      AddressSanitizer, R-188; and in `test` and `fuzz` builds the boundary `testing.boundary` that a sound trap
      abandons to, R-334. `std/profile` writes a Perfetto trace and a flame graph, `nya run profile`; `std/log`,
      metrics, exporters, inspectors and the control socket are `std` code over `context` and reflection.

## Structs, shapes and distinct types

### Structs and shapes

A struct is data and also a requirement: a type meets a shape when it has the shape's fields and attachments, checked at
compile time and never declared. A shape's function with a body is a default, and a shape may induce its members over
products and sums.

```nya
const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;

const Entity.weight := fn(entity: *Entity) -> u32 {
    return entity.health;
};

const weight_max := fn(items: Slice(*$T)) -> u32
requires T: Weighted
{
    return (items |> iter.map(fn(item) item.weight()) |> iter.max()).or(0);
};
```

```nya
// language/core
pub const Ordered := struct {};
pub const Ordered.compare: fn(left: *Self, right: *Self) -> Order;
pub const Ordered.(_ < _) := fn(left: *Self, right: *Self) -> b8 {
    return left.compare(right) == .less;
};

// a program
const Point := struct {
    x: s32;
    y: s32;
};
const Point.compare := Ordered.lexicographic(Point);
```

- [ ] ~~**R-040** A struct embeds another with `using`.~~ Dropped, a field of struct type embeds its layout and
      `entity.transform.position` reads it. One way to reach a field.
- [ ] **R-223** A struct is also a requirement, a shape: `requires T: Named` holds for any type with at least the fields
      of `Named`, of the same names and types, and the functions attached to `Named`, R-185, attached to it in a scope
      that counts, R-222. In a shape's attached functions `Self` names the member type, so a requirement reads as the
      signature a member writes, `const Weighted := struct {}; const Weighted.weight: fn(item: *Self) -> u32;`, and a
      type is checked by putting it for `Self` and comparing, never by asking whether it is already a member. The
      comparison is contravariant in parameters: a member's parameter must accept everything the requirement's can give,
      so a member taking `T` by value or `*T` meets `*Self`, one taking `*T` or `*mut T` meets `*mut Self`, and a member
      `fn(item: *mut T)` never meets `fn(item: *Self)`, which would let a generic body holding a `*T` write through it,
      R-047; a result is covariant only in that a returned `*mut T` meets a required `*T`. A requirement generic in
      `$R`, `from_residual: fn(residual: $R) -> Self`, is met by the member's overloads together, R-186, R-236, checked
      once per residual a `!` or `?` hands it. An attached function declared without a body is a requirement exactly
      when its type mentions `Self`, and a forward declaration otherwise, R-256. A constant attached to a struct without
      a value, and given none elsewhere in its scope, is a requirement whatever its type, `const Integer.bits: u32;` and
      an associated type among them; one given a value there is a forward declaration. The two differ because a function
      can nearly always mention `Self`, so a forgotten body is an error at its declaration, while a constant like `bits:
      u32` cannot. Either stands anywhere in its scope. A struct holding a requirement is a shape and never a value, and
      the error at a value of one names the declaration without its value, since a forgotten value makes a shape of any
      struct. One declared with a body is a default, as in a Haskell type class. Only the scope that declares a struct
      gives it bodiless functions or defaults. A member's own attachment wins; otherwise a default of a shape the type
      is a member of supplies the function, found through the index below, for a concrete type wherever its membership
      counts, R-222, and in a generic body only from the shapes its `requires` names, the shapes in the subject's
      declaring scope tried before those in the caller's, so a program's shape defaulting `map` leaves `.map` on a `std`
      `Monad` alone. Two such defaults at one step are an error at each use that needs the function, naming both, never
      at the declarations, R-186: a type meeting two shapes that both default `(_ < _)` errors at every `<` on it. `nya
      check` reports each type that meets two shapes defaulting one name as a `note` diagnostic, its message `<type>
      meets <ShapeA> and <ShapeB>, which both default <name>`, the two defaults its secondary spans, which leaves the
      exit code unchanged, under `nya check release` too, and `std` adds a default to a name another of its shapes
      already defaults only in a breaking release. The checker finds a default through an index from each attached name
      and operator to the shapes that default it, and membership is a memoized query per type and shape, so an operator
      on a concrete type never scans every shape. Only attached functions count, operators among them, never a free
      function that happens to take the type, so a type is a member only where its declaring scope or the shape's
      attached on purpose, R-222, and membership is checked at compile time without the type declaring it. A shape
      includes another by a clause on itself, `const Monoid := struct {} requires Self: Semigroup;`, and then requires
      and defaults all the other's names without restating them; a shape whose requirements include another's, written
      or so included, lies below it, so shapes form an inclusion order with `type` on top. A shape requires an
      associated type as an attached type constant, R-185, `const Foldable.Item: type;`, read in its requirements as
      `Self.Item` and met by the member's attachment, `const Countdown.Item := u32;`, where a type constructor's
      attached constant names the constructor's parameters, `const Mapped.Item := B;`. `language/core` declares
      `Equatable`, `Ordered`, `Hashable`, `Addable`, `Numeric`, `Integer`, `Signed`, `Unsigned`, `Float`,
      `IntegerLiteral`, `FloatLiteral`, R-310, `Vector`, `Enumeration`, `Structure` and `Sized(bytes)` this way, each
      requiring what the table below lists: `Ordered` requires `compare: fn(left: *Self, right: *Self) -> Order` and
      supplies `(_ < _)`, `(_ <= _)`, `(_ > _)` and `(_ >= _)` as defaults, `language/core` attaches `compare` to every
      integer, and `Integer` is the types `language/core` attaches the integer operations to, and their distincts, whose
      `offset` gives the `u64` and whose `bits` is the `u32` that the shape states, never the distinct type, R-033. A
      float is neither `Equatable`, `Ordered` nor `Hashable`, though it keeps the comparison operators, R-110:
      `f32.total_order` is IEEE 754's total order, and `Ordered.total(f32)` is the distinct `f32` ordered by it,
      declared `pub distinct`, R-044, so any module converts a run time `f32` into it, which attaches its own `(_ ==
      _)`, `(_ < _)`, `(_ <= _)`, `(_ > _)` and `(_ >= _)` from `total_order`, R-033, never the IEEE ones of `f32` nor
      `Ordered`'s defaults, so `-0.0` and `0.0` differ and a NaN equals itself. A program declares its own shapes the
      same way. A shape whose defaults reach each other without a requirement between them is a compile error at the
      shape, naming the cycle, since every type would meet it and recurse.

| shape                  | requires                                                                                           | members                                                                     |
| :--------------------- | :------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------- |
| `Addable`              | `(_ + _)` and `(_ - _)` over `Self`                                                                | every `Numeric` type and every vector but the `b8` and `f16` ones           |
| `Numeric`              | includes `Addable`; `(_ * _)`, the four comparisons as operators, and the constants `zero` and `one` | every integer and float type and their non-predicated distincts, R-154      |
| `Integer`              | includes `Numeric`, `Equatable`, `Ordered`, `Hashable` and `IntegerLiteral`; `minimum`, `maximum` and `bits`; `offset: fn(value: Self) -> u64`, the index a value stands for, R-278; never `/` or `%`, R-116 | `u8` to `u128`, `s8` to `s128` and their non-predicated distincts, so signed types are members, R-116 |
| `Signed`               | includes `Integer`; prefix `(-_)`                                                                 | the signed integers                                                         |
| `Unsigned`             | includes `Integer`; `(_ / _)`, `(_ % _)`, `(_ & _)`, `(_ \| _)`, `(_ ^ _)`, `(~_)`, and `(_ << _)` and `(_ >> _)` over `$U: Unsigned` | the unsigned integers |
| `Float`                | includes `Numeric`, `IntegerLiteral` and `FloatLiteral`; `(_ / _)` and prefix `(-_)`               | every float type but `f16`, R-199                                           |
| `Vector`               | the associated type `Lane: type`                                                                   | the built-in vectors, R-045                                                 |
| `Enumeration`          | induced, R-237                                                                                     | every enum, through `meta.kind`                                             |
| `Structure`            | induced, R-237                                                                                     | every struct, through `meta.kind`                                           |
| `Sized(bytes)`         | `meta.size_of(Self) == bytes`                                                                      | a type of exactly `bytes` bytes                                             |

A body generic over `Integer` divides through `math.div_truncate` and its siblings, which take every integer, R-116.

- [ ] **R-237** A shape may say how its members are induced over products and sums, as a structure on a product is
      induced from its factors: an attached compile time function `induced`, written once with `unroll for` over
      `meta.fields(T)` or `meta.variants(T)`, R-275, provides the shape's functions for every struct, tuple, array or
      union whose parts are all members and whose scope attaches nothing of its own, and for every such enum by
      `meta.enum_value`. `induced` is one plain generic function per function the shape requires, generic over the part
      types, with that function's signature and `$T` for `Self`, `const Equatable.induced := fn(left: *$T, right: *T) ->
      b8 { unroll for field in meta.fields(T) { ... } }`, so the checker types it once, R-084. `std` induces `Equatable`
      (part by part, and for a union the same variant with equal payloads), `Hashable`, `Sendable`, R-250, `Formattable`
      (the debug form, R-209), `Parseable` and `Serializable`, R-234, R-177, `Propagating` over every error union,
      R-036, R-253, `Plain`, the types without padding or pointers whose every bit pattern is valid, R-331, `Semigroup`
      and `Monoid` of `std/types`, R-375, part by part, so a struct of `Sum`s combines and has its `empty` with no code,
      and `Defaultable`, whose `default` is a type's declared default, R-117: `.{}` over its field defaults when every
      field has one, an array's element default repeated, a tuple's part by part, and `.none` for `?T`. `default` is an
      associated function, called through the type as every other is, R-185: `Settings.default()`. `Ordered` is not
      induced, because the order a product inherits from its factors is partial; a type states the lexicographic order
      in one line, `const Point.compare := Ordered.lexicographic(Point);`. A type leaves an induced shape with
      `@not(Equatable)` when its equality is a decision its parts cannot make. A float is no member of `Equatable` or
      `Hashable`, R-110, so a type with a float part is induced neither: it gets no `==` and is never a hash key. Nor is
      a raw pointer, R-110, so a type with a `*T` part gets no induced `==`: two equal trees in two arenas differ only
      by address, and which equality holds is the type's decision. A scope that attaches its own `(_ == _)` to a type
      leaves induced `Hashable` with it, and attaches a `hash` consistent with that equality or marks `@not(Hashable)`,
      so values that are equal never hash apart in a `Map`; an own `(_ == _)` with neither, on a type whose parts would
      induce `Hashable`, is a compile error at that attachment naming the type, whose `certain` fix offers both forms,
      R-141, and passing such a type to `requires T: Hashable` is a second, separate error. Induction over a type that
      holds itself, `Sendable` over `List(T)` through `next: ?*List(T)`, is coinductive: the type is assumed a member on
      the cycle and is one when its other parts are, for induced shapes only, never for a shape a program states by
      hand. Induced `hash` walks the parts, never the bytes, so padding and the unused bits of a packed `b1` word,
      R-239, never reach it, and each `b1` hashes as one bit. A program's shapes induce the same way.
- [ ] **R-373** A shape whose requirements apply `Self` to types, `Self($A)` or `Self($A, $B)`, is a constructor shape,
      R-223, and its members are type constructors, R-374: `requires M: Monad` holds for a constructor whose declaring
      scope attaches what `Monad` requires, `Option.pure` and `Option.bind`, checked by putting `M` for `Self` and
      comparing as R-223 does, so a body generic over `M` is checked once at its definition, R-084, and
      `maybe_port.map(fn(port) port + 1)` calls the attachment as a method. `language/core` attaches `Option.map` and
      `Result.map` itself, `pub` attachments of their declaring scope, so `.map` works with no import of `std/types`,
      and `Monad`'s default never applies to them, since a constructor's own attachment wins, R-375. A member's own `$`
      bindings match the requirement one way: `Result.map`, `fn(result: Result($T, $E), $transform: fn(item: T) -> $U)
      -> Result(U, E)`, meets `Functor.map` for `Result(_, E)` with `E` fixed. Membership is a memoized query per shape
      and constructor, keyed by the generic declaration and its fixed arguments, so `Result(_, A)` and `Result(_, B)`
      are two keys and `Lift(Option, _)` is `Option`'s, since what `Lift` returns has `meta.generic` `Option`. A member
      parameter marked `$` where the requirement's is plain meets the shape in compile time code only, where every
      argument is known, and a run time use through the shape is an error at that use naming the parameter, R-053, that
      use being the call that puts the member for the shape, R-143, never the generic body, and a requirement's `$`
      parameter, every `map`'s `$transform`, is met by a member's `$` or plain one. A generic function passes as an
      argument only to a `$` parameter, instantiated per use, never as a run time value, which is how a natural
      transformation passes. A constructor that misses a shape is reported with the attachment to write: `Parser(_)`
      does not meet `Monad`: missing `const Parser.bind := fn(value: Parser($A), $next: fn(item: A) -> Parser($B)) ->
      Parser(B)`. `$M` binds only a constructor, never a function returning a type, which would need higher-order
      unification.
- [ ] **R-374** A `_` among a type constructor's arguments leaves that parameter open and builds a type constructor, a
      compile time value of type `fn(T: type) -> type`: `Result(_, ParseError)`, `Either(String, _)`, `Array(_, 4)`, and
      with two `_` a constructor of two parameters, in order. It is the `_` that marks an operand in an operator's name,
      R-192. A section applies as any constructor, `Result(_, ParseError)(u16)` being `Result(u16, ParseError)`, and
      `$M($A)` binds back to it, R-120. `$A` binds the first parameter of kind `type`, so `std`'s constructors put their
      payload parameter first, as `Result(T, E)` does; another position is reached through a named half, `map_error`,
      R-375, never by binding `$M` elsewhere.
- [ ] **R-234** A type reads from text through an attached associated function
      `parse: fn(text: String) -> Result(Self, $E)`, R-185, `E` any error type with `requires E: Propagating`, R-036,
      R-253, called `u16.parse(text)`. `std`'s scalars fail with `convert.ParseError`,
      `union { empty; invalid: u64; overflow; }`, the offset of the first bad byte in `invalid`, and parse strictly,
      with `parse_with(text, .{ radix = .auto, underscores = true })` and `parse_prefix: fn(text: String) ->
      Result((Self, String), convert.ParseError)` beside it, giving the value and the rest of the text after it, R-213,
      with an options overload as `parse_with` has, so a caller parsing a sequence goes on with the rest. `radix =
      .auto` reads the prefixes R-262 gives literals, `0x`, `0o` and `0b`, and decimal otherwise. Strict `parse` takes
      decimal digits alone, with a leading `-` for a signed type only, so `s16.parse("+5")` fails with `.invalid(0)`. A
      type writes through `format`, R-209, so `std/serde`, `std/config` and `std/cli` fill a field of that type from a
      string with no table, and a value written and read back is equal, a property `std/check` tests for every type with
      both: `nya test` runs the round trip for every type attaching both `parse` and `format`, with no named call, as it
      runs a shape's laws for every membership, R-376. A scope that did not declare a type may attach both for its own
      calls, R-222, but `std/serde` reads a field through the shape, so a foreign type it fills is wrapped in a
      `distinct` that attaches them.

### Distinct types

A distinct type has its base's layout, fields and attachments and never mixes with the base or a sibling. Only its
declaring scope converts a run time value into it, unless its `requires` clause checks the value, so an exported parse
function can be the one way in. An untyped literal converts anywhere, its clause checked while compiling. It is also how
a scope gives a foreign type a shape. A `type` parameter that nothing uses tells instances apart at no run time cost.

```nya
const Meters := distinct f32;
const Seconds := distinct f32;
const MetersPerSecond := distinct f32;

const Meters.per := fn(distance: Meters, duration: Seconds) -> MetersPerSecond {
    return MetersPerSecond.(f32.(distance) / f32.(duration));
};

let distance := Meters.(100) + Meters.(0.5);
let speed := distance.per(Seconds.(9.58));
// `Seconds.(9.58).per(Meters.(100))` and `Meters.(1) + Seconds.(1)` do not compile.
```

```nya
// `Currency` is a phantom: no field reads it, and each currency is its own type.
const Money := distinct(Currency: type) s64;
const Euro := struct {};
const Dollar := struct {};

let total := Money(Euro).(250) + Money(Euro).(100);
// `Money(Euro).(1) + Money(Dollar).(1)` does not compile. `total * total` does: whether it means anything is the
// programmer's call, and the tests catch a wrong one.
```

```nya
// An `Enemy` is a `Player` under a new name: every field and default kept, and a type of its own.
const Player := struct {
    health: u32 = 100;
    armor: u32 = 0;
};
const Enemy := distinct Player;

let enemy := Enemy.{ health = 3 };
let left := enemy.health - enemy.armor;
// `let player: Player = enemy;` does not compile, `Player.(enemy)` does.
```

```nya
// `f32x3.length` is attached by this scope, so the distinct inherits it, and its scope attaches the shape's function.
const Velocity := distinct f32x3;

const Velocity.weight := fn(velocity: *Velocity) -> u32 {
    return convert.round_nearest(u32, velocity.length());
};
```

- [ ] **R-033** `distinct T` declares a type with the layout of `T`, assignable to neither `T` nor its siblings. A
      `distinct` of a struct is the same struct under a new name: every field, default, `requires` clause and layout
      kept, each field of the type the base gives it, read, written, matched and completed as on the base, R-028, R-146,
      and built by name, `const Enemy := distinct Player;` and `Enemy.{ health = 3 }`, R-102. It is a type of its own,
      so an `Enemy` is no `Player` without the conversion of R-044. What the base hides stays hidden: a `distinct` of an
      `@opaque` struct has no reachable fields where the base has none, R-133. A distinct type inherits the functions
      and operators attached to `T`, R-185, R-192, with the distinct type standing where a whole parameter or result
      type was `T`, `*T` or `*mut T`, or the payload `T` of a returned `?T` or `Result(T, E)`, and never inside any
      other type constructor, so two `Meters` add to `Meters`, a `Meters` never adds to a `Seconds`, and `String.bytes`
      on a `distinct String` still returns `Slice(*u8)`. A distinct made to carry a new order attaches its own `(_ ==
      _)` consistent with it, as `Ordered.total(f32)` does, R-223. Every operator attached to the base is inherited,
      `Money * Money` included, and never a free one over the base, R-192: whether a product of units means anything is
      the programmer's choice, not a compile error. A constant attached to the base becomes one of the distinct type by
      the same substitution, so `Meters.maximum` is a `Meters`. What `Integer` states with a type of its own, its
      `offset` and its `bits`, keeps that type over a distinct integer, whatever the base: `offset` of a `distinct u64`
      gives a `u64` and its `bits` is a `u32`, R-223. Its own scope attaches more, and a function attached under an
      inherited name replaces the inherited one. A `distinct` is how a scope gives a type it did not declare a shape
      membership, R-222. `distinct(...)` takes parameters as `struct(...)` does, R-051, and a `type` parameter nothing
      uses is a phantom, R-048: `const Money := distinct(Currency: type) s64;` makes `Money(Euro)` and `Money(Dollar)`
      two types, so adding one to the other is a type error. An untyped literal takes a distinct type wherever its base
      would take it, in any module, R-261, so `total * 2` over a `Money(Euro)` is a `Money(Euro)`, and the type's
      `requires` clause is checked on the literal while compiling, R-154.
- [ ] **R-044** `T.(x)` calls the operator `T.(_)`, R-192, the explicit conversion written with a type. A distinct type
      has one to and from its base: a run time value converts into it only in the module that declares the type, or that
      declares the type constructor that made it, unless the type has a `requires` clause, R-154, which then checks it,
      or is declared `pub distinct`, which makes its conversions public: `pub const Sum := pub distinct(T: type) T;`
      lets any module write `types.Sum(u32).(score)`. So a module that exports the type and a parse function makes the
      parse the only way in; a `distinct` struct needs `@opaque`, R-133, for that, since any scope may build one with
      `T.{ ... }` from run time values, R-102. An untyped literal converts in any module, `Meters.(100)` or `let d:
      Meters = 5;`, R-261, and a predicated type's clause is checked on it while compiling, R-154. Any other explicit
      conversion is a `T.(_)` declared like any operator, `const Meters.(_) := fn(length: Feet) -> Meters { ... };`, and
      only the scope declaring `T` or the source type may declare one, so no third party adds a conversion between two
      types it owns neither of. Distinct and predicated types stay out of the implicit relations of R-279: `T.(_)` is
      their one conversion. A lossy numeric conversion stays a `std/convert` call that names its rounding, R-031. A `.{
      ... }` is never converted with `T.(.{ ... })`: it takes its type from its place or as `T.{ ... }`, R-102. `T.(x)`
      with an untyped literal `x` is that literal typed as `T` for every `T` that takes it, R-261, R-310, with no
      operator declared. `language/core` attaches to each scalar `T.(_)` over the types that widen into it, R-031, so
      `u64.(count)` widens a `u32` where nothing expects a `u64`; every other scalar conversion is a `std/convert` call,
      R-031.

## The requires clause

A `requires` clause states what must hold, on a function's inputs and result, a type, a scope or a variable. It is
checked at run time, not proved, and the simulation and the fuzzer run every clause. Only entries over constants and
compile time parameters fail the build.

```nya
const Stack := struct(T: type, capacity: u64) {
    items: T[capacity] = .{};
    count: u64 = 0;
} requires capacity > 0 and count <= capacity;

const Stack.push := fn(stack: *mut Stack($T, $capacity), item: T)
requires stack.count < capacity
{
    stack.items[stack.count] = item;
    stack.count += 1;
};
```

```nya
const Score := distinct u8 requires value <= SCORE_MAX;

const Tank := struct {
    capacity: u32;
    level: u32 = 0;
} requires level <= capacity and (capacity > 0 or level == 0);

let mut health: u32 = HEALTH_MAX requires health <= HEALTH_MAX;
health -= 30;

const clamp := fn(value: s32, low: s32, high: s32) -> clamped: s32
requires low <= high and low <= clamped and clamped <= high
{
    return math.max(low, math.min(value, high));
};

const divide := fn(dividend: u64, divisor: u64) -> (quotient: u64, remainder: u64)
requires divisor > 0 and quotient * divisor + remainder == dividend and remainder < divisor
{
    return (dividend / divisor, dividend % divisor);
};
```

- [ ] **R-240** `requires` is the one way to state what must hold, and anything that holds a value takes it. A clause is
      one conjunction: boolean entries joined by `and`, an `or` only inside parentheses, so a failure names exactly one
      entry, R-084. A clause is pure by `std/check`'s rule, R-391, one of the checks every build runs, R-138: it takes
      no `*mut` and writes no context. On a function it stands on its own line between the signature and the body, where
      Rust puts `where`, so the head says everything a caller must bring before the body begins; everywhere else it
      trails what it constrains, after the body where there is one. A signature's clause, `limit` included, is the
      function's, whatever type its result is: in `fn() -> struct { a: u32; } requires a > 0 { ... }` the function
      requires. A type written in a result takes no clause of its own; one that needs it stands in a `const` or in
      parentheses, `fn() -> (struct { a: u32; } requires a > 0) { ... }`. So it covers a type's parameters and fields,
      `struct(T: type, capacity: u64) { ... } requires capacity > 0 and count <= capacity;`, its parameter entries
      checked when the type is instantiated and its field entries when the struct is built, at the end of the outermost
      statement or bare block that writes into it, in any frame, so a callee writing through a `*mut` into it is checked
      at the end of its own writing statement, the bare block and a local of `meta.unwritten`, below, being the two ways
      to defer a check, when a call that took a `*mut` into it returns, and when a `*mut` to it, or a pointer derived
      from one, is stored into memory; a scope's parameters, `scope ring(slots: u64 = 8) requires slots > 0;`, checked
      at each import that sets them; a function's inputs, `requires stack.count < capacity` on the line after `fn(stack:
      *mut Stack($T, $capacity), item: T)`, checked at entry after the defaults, in written order, R-326, and its named
      return, R-319; a distinct type's values, `distinct u8 requires value <= 10`, R-154, checked on conversion and,
      over a struct, wherever a struct's own clause is, since its fields can be written, R-033; and a variable, `let mut
      health: u32 = 100 requires health <= HEALTH_MAX;`, checked on its initializer and after every assignment, and
      `&mut` of it stands only directly as a call argument, the clause checked when that call returns. A field has no
      clause of its own: the struct's one clause, after its body, says what the struct keeps true. `&mut` of a field the
      clause reads stands only directly as a call argument, which the checker enforces once it knows the field's struct,
      so the check when that call returns follows every such write. A clause is checked at run time, not proved. The
      checker decides an entry only when it reads nothing but constants and compile time parameters. An entry it decides
      false is a compile error whose primary span starts at the construct where this requirement checks it, R-143: the
      type instantiation for a type's parameter entry, the entry itself, in its declaration, for a type without
      parameters, the struct literal, its `.{`, for a field entry of a constant, the `scope` import expression for a
      scope's parameters, the call for a function's input entry, and the function's name where it is used as a value. A
      clause syntax error spans what the reader wrote wrong: the unparenthesised `or`, the `requires` of a field, the
      `&mut` that does not stand directly as a call argument, the impure call inside an entry, and a named return's name
      that is a parameter's or is `result`. Every other entry is input to the two main tests. Under deterministic
      simulation, R-224, `sim.run` checks at every step every struct and variable clause of every value reachable from
      the model state and `context.state`, walked by reflection as the digest walks it, each pointer followed once;
      other values are checked by the write schedule alone. Under property tests and fuzzing, R-166, only the clauses
      the generated values meet directly reject a draw, within a budget: the test function's parameter types, their
      distinct predicates and their struct clauses. Any clause failing deeper is a finding, reported with its seed and
      shrunk. So a rare failure is found by a seed, and a program with a known one still builds and runs while its
      author works on something else: correctness comes from the tests, the compiler stays fast. A failed entry traps
      with kind `predicate`, R-121, naming the entry and printing every value it reads, and the simulation reports the
      seed that reached it: `sim.run` records the first failed entry as `run.fail` records a failure, its message the
      entry as the trap names it, with the seed and the step; a trap inside an entry's own evaluation, an overflow in `a
      + b < bound`, is reported as `predicate` naming the entry, with the inner kind as its cause. `assert condition;`
      is the same check at one point in a body, and its condition is pure by the same rule, so removing it removes
      nothing else. A clause belongs to the module that declares it. Value clauses and `assert`s are on in every build
      by default; an executable turns them off in `build.nl`, `build.add_executable(builder, .{ ..., checks = .off })`,
      or per module, `checks_off = .{ "src/hot" }`, and then they are neither compiled nor run, except in `debug`,
      `test` and `fuzz` builds, which ignore `checks = .off`, R-121. A distinct type's clause is its checked constructor
      and stays on, R-154. Bounds, overflow and tag checks, R-121, are not clauses and stay, and a removed clause is
      never an assumption, R-121. Clauses over type and scope parameters are part of the build and always hold. Input
      crosses into a clause through `convert.checked`, a checked `math` call, R-032, or a `parse` returning a `Result`,
      R-234, never by trapping on what a user typed. `convert.checked` rests on `meta.value_broken(T: type, value: *$V)
      -> ?meta.Expression`, which gives the first entry of `T`'s own clause that the value breaks, a distinct type's
      predicate or the clause of a struct or a union, and `.none` where it breaks none. `V` is `T`, or, where `T` has a
      clause, the form of it that has none: the base of a distinct type, a struct whose fields have the same names,
      order and types in the same layout, R-252, or a `const`-bound union whose variants have, its tag's type the same,
      R-330; any other is an error, so a distinct type without a clause keeps R-044. So a value is asked before it is a
      `T`, and `convert.checked(T, value)`, whose `value` may be that form, gives the same bytes as a `T` only after
      `.none`. At run time that entry is its text, `meta.source(entry)`, and its `span`, both constants, and reading
      anything else of it there is an error, R-290. It answers in every build, `checks = .off` or not, since the program
      asks and that setting removes only the checks nobody wrote. It never traps, but where the thread's stack ends,
      `stack`, which no clause can foresee: an entry whose own evaluation would trap, an overflow in `start + count <=
      bound`, counts as broken, and so does one that reads a byte nobody wrote where R-277's mask is kept. So every step
      of such a clause must be one that can answer. A clause that reaches a C function, `asm`, a call through a run time
      function value, and so one that allocates, or a recursion without `limit depth`, R-067, is an error at the call
      that asks, naming the path to that step. That a loop in it ends is not promised, as nowhere, R-067.
      `meta.field_set(target, field, value)` is a write of one field, as `target.field = value` is, the field named by
      an entry of `meta.fields`, R-072: the value is checked as that field's type, and the clause of the struct as after
      any write. A local that `meta.unwritten(T: type) -> T` initializes, the one place it may stand, is room for one
      value and none yet: its bytes read as a slot of `meta.storage` nobody wrote, R-277, and a write to one of its
      fields, `meta.field_set(&mut local, ...)` and a call given `&mut` of the field among them, is checked as that
      field's type alone. Its clause is checked wherever the function reads it whole: copies, passes or returns it, or
      takes `&` or `&mut` of it for anything but `meta.field_set` and `meta.value_broken`. A bare `or` in a clause is an
      error at the `or`.
- [ ] **R-319** A function may name its return, `-> root: u64`, or the fields of a returned tuple,
      `-> (quotient: u64, remainder: u64)`, whose type stays the tuple `(u64, u64)`, R-213. The name is a label for the
      function's clause only, never a variable: the body cannot read or assign it, there is no bare `return`, and
      `return expression;` stays the one exit, R-050. An entry naming it is checked at every `return`, once the value is
      built and before the defers run, R-056, while every other entry stays checked at entry. On a `Result(T, E)` or a
      `?T` the name binds the success payload, `-> port: Result(u16, E) requires port >= 1024`, and a return of an
      error or `.none` checks no entry naming it. A parameter read in such an entry is its value at return; there is no
      `old`, and a test that needs the state at entry copies it. A failed entry naming the return traps with kind
      `predicate` and names the function as at fault, not its caller. Every rule of R-240 holds: one conjunction, pure,
      on in every build, off with `checks = .off`. `result` is no word of the language: a clause on the return value
      needs a named return, and a name that is also a parameter's is a compile error. There is no `ensures` keyword,
      so `requires` stays the one way to state what holds. Entries naming the return are oracles the tests drive:
      `testing.contract`, R-320, calls a function on drawn arguments and lets its own clause judge.

## Sharing between threads

Threads share a value only through a type marked `@synchronizes`: a mutex, a channel or an atomic, all `std` code. Each
lock and atomic crosses `context.threads`, so the simulation picks the interleaving, and a race detector in test builds
finds a plain store another thread sees without one.

```nya
const squares_fill := fn(squares: Slice(*mut u64), first: u64, tally: thread.Mutex(u64)) {
    for index in 0 .. squares.count {
        squares[index] = (first + index) * (first + index);
    }
    tally.locked(fn[squares](total) { *total += squares.count; });
};

const threads_tour := fn() -> Result(void, error.Error) {
    let tally := thread.Mutex.create(u64, 0)!;
    defer tally.destroy();

    let mut squares := u64[64].{};
    let (low, high) := slice.split_at_mut(squares[..], 32);
    thread.group(fn[low, high, tally](workers) -> Result(void, error.Error) {
        workers.spawn(.{ name = "low", context = context.for_thread(.{}) }, fn[low, tally]() {
            squares_fill(low, 0, tally);
        })!;
        workers.spawn(.{ name = "high", context = context.for_thread(.{}) }, fn[high, tally]() {
            squares_fill(high, 32, tally);
        })!;
    })!;
};
```

- [ ] **R-235** Threads share a value only through a type in the induced shape `Sendable`, R-250, whose shared members
      are the types marked `@synchronizes`. The mutex, `thread.Mutex(T)`, and the channel are a library, `std/thread`,
      not the language, and `Atomic(T)` is `std/atomic`'s, R-202, each marked `@synchronizes`. Locking, unlocking and
      every atomic operation are crossings of `context.threads`, R-224, so `std/sim/schedule` decides their interleaving
      under simulation. A mutex is read and written only inside `mutex.locked(fn[...](value: *mut T) { ... })`. Keeping
      the pointer past the literal is a bug the race detector of R-297 finds, not one the checker rejects. Disjoint
      slices of one array may go to different jobs, `slice.split_at_mut`, without a lock.
      `slice.split_at_mut(values, index)` returns `(values[..index], values[index..])` as writing slices, and an `index`
      past `values.count` traps with kind `bounds`, as slicing does, R-121. A `thread.Mutex(T)` is a copyable handle:
      every copy shares one lock and its state, so it is passed and captured by value, and whoever calls
      `thread.Mutex.create` calls `destroy`, its `#resource.Release` function, once, R-318. The destroy is unchecked: a
      missing one is a leak the leak checker reports, R-188, and a second one through a copy is its double release,
      R-318. A slice of an array is the `language/core` struct
      `Slice(*mut T)`, R-277, so the halves `slice.split_at_mut` returns are two values of it. That they need nothing
      more is the acceptance test of R-250. The channel is `thread.Channel(T)`, made by `thread.Channel.create(T,
      capacity) -> Result(thread.Channel(T), error.Error)`, a copyable handle as `thread.Mutex(T)` is, with `send(value)
      -> Result(void, thread.Closed)`, `receive() -> ?T`, `.none` once it is closed and drained, `close()`, and
      `destroy`, its `#resource.Release` function, which its creator calls once, R-318.
- [ ] **R-333** nya's memory model is C++20's without `consume`. Plain accesses are non-atomic, and a data race on a
      non-atomic location is illegal behaviour, R-325, which the race detector of R-297 finds and no build gives a
      meaning. `std/atomic` holds the five orderings of R-202, `atomic.fence(ordering)`, whose `.relaxed` form is legal
      and orders nothing, as in C++20, a failure ordering on `compare_exchange` that defaults to the strongest one legal
      for its success ordering, and `compare_exchange_weak`, which may fail spuriously and under simulation fails on a
      seeded share of calls. Both are `compare_exchange(expected: T, desired: T, success: Ordering, failure: Ordering)
      -> Result(T, T)`, `failure` defaulted as above, giving `.value(previous)` when they store and `.error(actual)`
      when they do not, as Rust's do; the spurious share is a `std/sim` option given as a number, 1 in 8 by default.
      Under `std/sim/schedule`, every thread blocked with no pending timer is the finding "deadlock", printed with every
      thread's stack as a finding of R-336, beside R-314's "no progress"; a thread locking a `Mutex` it already holds is
      the same finding at once. `Atomic(T)` over `std/mmio` memory is a compile error, since device memory is volatile
      only, R-181: device memory is a `mmio.Register(T)`, made by `mmio.at(T, address)`, and an `Atomic(T)` placed in a
      `Register` or built from its pointer is the error, reported at the `Atomic` instantiation. An ordering an
      operation cannot take, `load` with `.release` or `.acquire_release` and `store` with `.acquire` or
      `.acquire_release`, is a compile error at the ordering argument, which is always a constant enum literal, "`load`
      takes `.relaxed`, `.acquire` or `.sequential`" and "`store` takes `.relaxed`, `.release` or `.sequential`".

## Inline assembly

Assembly is an expression block with an architecture parameter and an operand list. LLVM checks it at compile time for
every architecture, and a fallback arm keeps the portable and simulated builds on the same function.

```nya
const build := scope "std/build"; // `build.target` and `build.mode`, R-197

const cycles_read := fn() -> u64 {
    return switch build.target.arch {
        case .x86_64: {
            let (low, high) := asm(.x86_64)[out low: u32 = eax, out high: u32 = edx] { "rdtsc" };
            let high_wide: u64 = high;
            (high_wide << 32) | low
        };
        case .aarch64: asm(.aarch64)[out ticks: u64 = x0] { "mrs x0, cntvct_el0" };
        case _: context.profiler.now();
    };
};
```

- [ ] **R-241** Inline assembly is a block in any function: `asm(.x86_64)[in rcx = counter, out low: u32 = eax, out
      high: u32 = edx] { "rdpmc" }`. The architecture is its parameter, and its operands stand in its operand list, a
      form of its own and not a capture list, since captures name locals only, R-053, R-221: `in` binds a value to a
      register, `out` names a result, `inout` both, named and typed as an `out` and then given its input, `[inout total:
      u64 = rax = start + 1]`, and `clobber rdx, memory` lists what else it changes. One register both `in` and `out` is
      an error whose `certain` fix writes `inout`. A block without operands and clobbers leaves the list out,
      `asm(.x86_64) { "pause" }`, and `[]` is an error whose `certain` fix deletes it. The text of an `x86_64` block is
      in Intel's syntax, the destination first and no `%` before a register. The block is an expression whose value is
      its `out` operands, one as itself, several as a tuple and none as `void`, the empty product, R-213. `nya`
      assembles the text for the named architecture through LLVM and checks every mnemonic and register at compile time.
      An assembler error's primary span is the bytes LLVM's assembler reports, mapped through the string literal back to
      the source, R-143: the mnemonic of an unknown instruction, or of one whose extension the block does not state, and
      the operand naming an unknown register, system register or option. A register in the operand list that the block's
      architecture lacks is the error at that register's token, and `asm(.wasm64)` the error at `.wasm64`. Every build
      emits the block as LLVM inline assembly whose constraints are the operand list, R-069, so it costs no call and
      nothing is guessed; a backend test of R-241 lowers a function holding a block in every build mode and finds the
      block as one LLVM inline `asm` call inside that function, its constraint string built from the operand list, and
      no call to another function for it. A block for another architecture than the target's is checked and left out,
      and a function choosing per architecture switches on `build.target.arch`, R-197, with a fallback in plain code in
      its `case _` arm, so the simulated and the portable build run the same function. A `riscv64` block states the
      extensions it needs, `asm(.riscv64, .{ .v })`, and the per-function target features of R-232 enable them for its
      function. The list is a `Slice(*cpu.Feature)`, and `std/cpu` names each `riscv64` extension by LLVM's RISC-V
      target feature name, `.m`, `.a`, `.f`, `.d`, `.c`, `.v`, `.zba`, `.zbb`, `.zbs` and the rest, so nya keeps no
      table of its own. `asm(.wasm64)` is an error, R-285. The checker treats a block as opaque, as it treats `@naked`,
      R-180: it reaches no context, so a block touching memory says `clobber memory`, and a `requires` around it states
      what the surrounding code assumes, R-240.

## Names and declarations

### Constants, locals and header blocks

One keyword pair introduces every name, so a reader finds a declaration by its first word. Case tells a type from a
value. Declarations have no order, R-198, and a header block exists only to be read.

```nya
const QUEUE_COUNT_MAX := 64;
const FRAME_BUDGET_MS: f32 = 16.6;

const variables_tour := fn() {
    let count: u32 = 3;
    let mut visits: u32 = 0;
    visits += count;

    const geometry := scope {
        pub const area := fn(width: f32, height: f32) -> f32 {
            return width * height;
        };
    };
    const .{ area } := geometry;
    let floor := area(4, 2.5);
};
```

```nya
const Entity: type;
const Entity.is_alive: fn(entity: *Entity) -> b8;
const main: fn() -> Result(void, error.Error);
```

- [ ] **R-210** Every name is introduced by `const` or `let`, whatever it names: a number, a type, a function or a
  scope, since each is a first class value, R-238. The form with `:=` infers the type, the form with `:` and `=` states
  it, and the form with `:` alone declares ahead, R-256. `const name := value;` is a constant, always evaluated at
  compile time, in a file scope or in a body, its value reading only constants and compile time parameters, so a body
  constant reading a run-time local or parameter is a compile error at the name read: `const Counter := struct { clicks:
  u32 = 0; };`, `const area := fn(shape: *Shape) -> f32 { ... };`, `const io := scope "std/io";`, `const Entity.alive :=
  fn(...) ...;`. `let name := value;` is a local, read-only, and a parameter is a read-only local, as `let`; a parameter
  is bound in its function body's own block, so a `let` or pattern binding at the body's top level that names a
  parameter binds one name twice in one block; it is never reassigned; `let mut name := value;` may be reassigned,
  R-047, and one initialized from an untyped value in R-261's sense, a literal, a folded literal expression such as `2 +
  3`, a negated literal, an untyped constant or a tuple with one of them as a part, states its type, `let mut frames:
  u64 = 0;`, R-261, so a counter never becomes an `s32` by default. A bare `true` or `false` is the exception and gives
  a `b8`, `let mut added := false;`, its type written only for a `b1`. A file scope holds only `const`: there is no file
  level `let`, R-200, and a function sees its parameters, its locals, constants and the context, nothing else. So a
  function declared in a body may name its parameters and locals after any local of that body, a `let mut` included,
  which it does not shadow, since it never sees it; a constant of the body it does see, and naming one is the shadowing
  error. The language's own types are named in lowercase: scalars, vectors and matrices, `u8`, `f32x3`, `f32x4x4`,
  `char`, and `void`, `noreturn`, `type`, `scope` and `c_fn(...)`. Every other type is in `PascalCase`, `String` and the
  shapes of `std` included; every other constant is `snake_case`, or `SCREAMING_CASE` for a plain value, so the case
  shows what the name holds; a name breaking its case is an error of the `std/check` check of R-246, as R-238's
  stated-name check is, with a `certain` fix writing the conventional case. A struct field keeps `name: Type = default;`
  with no keyword, so a keyword at the start of a line always opens a declaration. A `let` or a pattern binding in an
  inner block may shadow a parameter or a read-only local of an enclosing block, and inside that block the name means
  the inner binding. A `let`, a `let mut`, a pattern binding or a parameter, a `$` one included, may take a name of the
  prelude, R-258, at any level of a body, and in its block the name means the local wherever the program writes it,
  `#tag.Key` included, and before a `.` as well: after `let Range := row;` the member `Range.walk` is the field or the
  method of the local, whatever the prelude's type of that name has attached; what the prelude's own templates and
  shorthands write still means the prelude's, R-271. A reserved word, R-270, is no name and stays refused. Shadowing an
  outer `let mut`, binding one name twice in one block, except as overloads of a function, R-186, or as `const _`,
  R-064, or shadowing a constant is a compile error naming both, a local over a prelude name alone excepted. `value` in
  a clause, R-154, and a name a macro's quote writes, R-255, shadow by their own rules.
- [ ] ~~**R-103** `const NAME: Type = value;` declares a constant with a stated type.~~ Replaced by R-210, which
      states every declaration form.
- [ ] **R-256** A scope may open with a header block of forward declarations: `const Entity: type;`, `const
      Entity.alive: fn(entity: *Entity) -> b8;`, `const main: fn() -> Result(void, error.Error);`, each defined further
      down in the same scope with exactly that type. `pub` stands on a forward declaration exactly when it stands on the
      definition, and one that differs is an error whose `certain` fix writes it as the definition has it, R-141. A
      declaration without a value is a shape requirement exactly when R-223 says so, an `@c_import`, R-057, and
      otherwise a forward declaration, wherever it stands; a forward declaration after the first definition is an error
      whose fix moves it into the header block, R-141. A function body has no header block. Order is never the reason,
      since resolution has no order, R-198; the list is there to be read, the way a C header opens with what a file
      provides. A forward declaration without its definition is an error naming it, but for a constant attached to a
      struct, which is then a requirement, R-223; on any other type it stays the error. Defaults stand only on the
      definition: a forward declaration is a type, and a function type has none, R-063. A default written in a forward
      declaration, or in any function type, is a compile error at its `=`, whose `certain` fix removes it from the type,
      R-141. `requires` and `limit` stay with the definition, but a shape requirement may carry a `requires` clause,
      `Traversable.traverse`'s `requires F: Applicative`, which a member's own clause may weaken and never strengthen. A
      header block that names a function names every overload of it, R-186, so a definition no header line matches is an
      error naming the closest, and the header line it names is not reported again as a forward declaration without its
      definition, R-142, and the list cannot go stale. The declaration form stands in a `.ni` file, R-086, and at the
      top of a scope. A forward declaration standing after a definition or without one, and a definition no header line
      matches, are errors at its declared name.

- [ ] ~~**R-119** No variable lives at the top level.~~ Replaced by R-210, which keeps file scopes to `const` and
      says what a function sees.
- [ ] **R-122** Identifiers are ASCII: a letter or `_`, then letters, digits and `_`. A `\` and one or more spaces
      inside a name are no part of it, as in Jai, so that names line up: `let size\   _x := 2;` declares `size_x`, and
      so everywhere a name stands. The rest of the name, a letter, a digit or `_` first, follows on the same line. A `\`
      in a name without a space behind it, or with a tab, a line break or nothing of the name behind the spaces, is an
      error there, and so are a reserved word and the prefix of a literal, R-195, written with padding, since neither is
      a name. Names are compared, printed and written into symbols and dumps without their padding, a name's place
      covers it, and a rename writes the new name without any. A quotation of source keeps the padding it is written
      with: the lines under a diagnostic, and the `text` of a JSON span and of `-compiler_dump fold`. Comments are `//`
      to the line's end, `///` documenting the declaration below and `//!` the file, standing above its scope line, a
      `//!` anywhere else being an error whose `certain` fix moves it there; there is no block comment. The reserved
      words are the core's `scope`, `const`, `let`, `mut`, `pub`, `fn`, `struct`, `union`, `distinct`, `switch`, `case`,
      `loop`, `limit`, `break`, `continue`, `return`, `defer`, `asm`, `quote`, `requires`, `block`, `enum` and `as`, and
      `language/core`'s `if`, `else`, `while`, `for`, `in`, `unroll`, `and`, `or`, `not`, `is`, `with`, `tail`, `true`
      and `false`, R-270; a word after `limit`, as `iterations` and `calls`, is a word of that form, never reserved.
      `limit` itself is reserved everywhere, so it names no declaration, parameter or label, and stands elsewhere only
      after a `.`, R-257, or as a member's name; one that neither a word of a clause nor a bound follows, `return count
      limit;`, or that a statement goes on with on its line, `const x := 1 limit;`, is an error at that word, which
      offers no `;`. A member of a `struct`, a `union` or an `enum` may be named by a reserved word, `enum { limit;
      tail; }`, since it is read behind a `.`, `.limit`. A pattern or a literal names such a field with its value, `.{
      limit = 3 }` and `.{ limit as bound }`, never in the short form, which would bind or read the word. Numbers lex by
      R-262.

## Functions

### Declaration and return

A function is a constant whose value is a function literal. Every exit is a `return`, so no value hides in a body's last
line. A typed hole lets the signature and its tests come before the body.

```nya
const Direction.turn_right := fn(direction: Direction) -> Direction {
    return switch direction {
        case .north: .east;
        case .east: .south;
        case .south: .west;
        case .west: .north;
    };
};

const InputAction.display_name := fn(action: InputAction) -> String {
    return switch action {
        case .jump: "jump";
        case .fire: "fire";
        case _: "game action";
    };
};
```

What gives a value, and what is a statement. A form gives its value in every place an expression stands, R-061:

| form                                                     | its value                                                     | rule         |
| :------------------------------------------------------- | :------------------------------------------------------------ | :----------- |
| `{ ... }`, `[captures] { ... }`                          | its last expression without `;`                               | R-061, R-066 |
| `block:name { ... }`                                     | its last expression, or what `break name value;` gives        | R-284        |
| `switch`                                                 | the arm that matches                                          | R-046        |
| `if`, `if let`, a condition with `and let`, with `else`  | the branch that runs                                          | R-275        |
| `loop`, `while`, `for`                                   | `void`; a `loop` no `break` leaves is `noreturn`              | R-284, R-275 |
| `unroll for`                                             | `void`                                                        | R-275        |
| `with a = b { ... }`                                     | its block's, built before the field is restored               | R-200, R-061 |
| `@trace("name") { ... }`, a block behind its marks       | its block's                                                   | R-073, R-134 |
| `quote { ... }`                                          | the code, a `meta.Code`                                       | R-255        |
| `tail f(x)`                                              | none, since it leaves: the operand of a `return` alone        | R-390        |
| `asm`                                                    | its `out` operands                                            | R-241        |
| `if` without `else`                                      | a statement                                                   | R-061        |
| `if condition: return;` and every form with a `:`        | a statement, a guard alone                                    | R-270, R-275 |
| `return`, `break`, `continue`                            | statements of the type `noreturn`, so a block may end in one  | R-060        |
| `defer`                                                  | a statement, which runs at the block's exit                   | R-056        |
| `let`, `let ... else`, `const`                           | statements, which bind names                                  | R-210, R-212 |
| `a = b`, `a += b`                                        | statements                                                    | R-116, R-269 |

- [ ] **R-050** A function is a value, `fn(parameters) -> Return { body }`, R-053, and a named function is a constant
      holding one, `[pub] const name := fn(parameters) -> Return { body };`, at file scope or in a body alike. A body
      returns only through `return`: its last expression is never its value, so every function that returns a value ends
      in `return`, `return switch x { ... };` included, except that a body whose end a `noreturn` expression ends,
      R-060, needs no `return`: a call returning `noreturn`, a `loop` no `break` leaves, R-284, and `return`, `break`
      and `continue`, so an event loop needs no dead code after it, and a function whose return type `void`'s `.{}`
      wraps into by R-120, `Result(void, E)` among them, may reach its end and returns that wrap, R-035. One rule covers
      every block: a block used as a value ends in a bare value, and a function body never does. The branches of an `if`
      or `switch` used as a value, R-061, and a capture block, R-066, are blocks used as values; the one-expression
      function literal of R-219 has no block, its expression being the value. A constant declared with a type and no
      value is a requirement of a shape when R-223 says so, `const Writer.write: fn(writer: *mut Self, data: Slice(*u8))
      -> s64;`, an `@c_import`, R-057, and otherwise a forward declaration, R-256. A function type may leave out its
      parameter names, `fn(Hero) -> Result(void, E)`. The return may carry a name for the clause, `-> root: u64`, R-319,
      which the body never sees.
- [ ] **R-061** Every control form is an expression, and it gives the same value wherever an expression stands: as the
      value of a `let`, a `const`, an assignment or a `return`, as an argument, a field, an element or an index, in
      parentheses, as the last operand of a chain of operators, `1 + if c { a } else { b }`, as the body of an arm or
      behind `break name`, in a compile-time run and in the program alike. The table above says which forms these are.
      `switch` is core and `if` a prelude template over it, R-275, under the same rule: used as a value, every branch
      ends in an expression without `;`, and a missing `else` or case is a compile error, one that names the `if` as
      written, R-272. Its branches give one type: a branch whose value is untyped takes the type of the typed ones, `if
      c { size } else { 1 }` being a `u32` with `size`, and where every branch is untyped the whole is, R-261. The same
      holds for the values a labelled block gives with `break name value;`. A branch that never reaches its end, since a
      `return`, `break`, `continue` or a call of `noreturn` ends it, gives no type, so the others decide, and where none
      reaches its end the form is `noreturn` and fits every place, R-060. As an operand, an index or an argument a value
      of `noreturn` decides nothing: the values beside it and the place choose the operator, conversion or overload as
      they would beside a value of any type. Where that leaves several, or an operator or a clause would ask for its
      type, none is chosen and the whole is `noreturn`, since it is never evaluated to its end: what stands before the
      value runs and nothing behind it does. So `y + { return 1; }` is of `y`'s type, `a[{ return 1; }]` is `noreturn`,
      and so is `1 + { return 1; }` where no place says a type. Called, such a value is an error at the callee, `({
      return 1; })(2)`, since it never exists and there is nothing to call. Where every branch ends in a `void`
      expression without `;` the form is `void`, and one that gives a value beside one that gives `void` is an error at
      the later. Where the place wants `void`, as `let v: void =` does, a branch may end without a value, and in a
      statement each branch ends as it likes, what it gives being dropped. The value is built before the block's defers
      run, R-056, and a form is evaluated in its turn among the operands around it, R-326. A form that ends in a block
      ends its expression: an operator behind it, on its line or a later one, and a call or a member that touches the
      last `}` are an error whose `certain` fix writes the form in parentheses, `(if c { a } else { b }) + 1`. In the
      head of another form it stands in parentheses too, R-270. A function still returns such a value with `return`,
      R-050. `else _` takes a block or another `if`, a `requires` entry over its `meta.Code` operand, `requires
      (otherwise.kind == .block or otherwise.word == "if")`, R-268, so `else if` and `else if let`, R-212, chain, `else
      2` fails the build, and a chain used as a value needs its final `else`. An `if` used as a value without its final
      `else` is an error at the last `if`, where the `else` goes.
- [ ] **R-060** `noreturn` is `language/core`'s `pub const noreturn := union {};`, the return type of a function that
      never returns and the type of `return`, `break`, `continue` and a `loop` without `break`, R-401. Those three are
      statements and no operands: where a value goes, a block that ends in one stands for it, `if c { size } else {
      return; }`. A call to a function returning any union without variants ends its path for exhaustiveness and
      initialization, R-212. Such a union is the empty type, R-215, of size 0: a struct, tuple or array holding a
      `noreturn` by value, `noreturn[N]` with `N > 0` included, is empty, and a payload any by-value part of which is
      empty needs no arm, so coverage skips it, the induction of R-237; `noreturn[0]` holds one value, as `void` does,
      and a `Slice(*noreturn)` is always empty. For coverage a pointer to an empty type is itself empty, so a payload
      that holds one, `(*noreturn, Slice(*noreturn))`, needs no arm in a `switch` on the value; behind a pointer R-046
      holds.
- [ ] **R-064** A result of a type `Result(T, E)` or of a function marked `@must_use` is used or discarded with `_ =
      call;`, and any other result may be dropped. `_ = call;` is the one discard form: `let _ := call;` is an error,
      and its `nya fix` rewrite is a library check's, R-246, the error carrying the certain edit to `_ = call;` that
      `nya fix` applies. A parameter named `_` is discarded the same way: the function takes the argument and has no
      name for it. `const _ := value;` declares a tagged declaration with no name, which only its tag reaches, R-175,
      any number per scope: its identity, for its symbol, hot reload and crash reports, R-025, is the tag's type and the
      values of the tag's key fields, which the tag type marks `#tag.Key`, so a command's name or a route's method and
      path, never its help text, and moving or editing it keeps it. A tag may attach `label`, `const Tag.label:
      fn(value: *Tag) -> String`, R-185, whose text is printed in place of `_` wherever a symbol of the declaration is
      shown: traces, crash reports and `nya query` output. Two `_` with equal keys in one scope, or a `_` without a tag,
      fail the build. The compiler's errors about a `_` declaration stand at its declared name, the `_`, R-143: of two
      with equal keys the later, the earlier a secondary span. A statement that does nothing is an error at the
      statement: an expression whose value is dropped and whose outermost form is a name, a literal, a field, an index
      or an operator that is not a call, `stop;` or `n == 2;`, where `stop();` or `n = 2;` was meant, and the help
      offers the call where the name is a function's. A postfix `!` or `?`, `|>`, an assignment and an arm's value,
      R-046, are no such statement.
- [ ] **R-216** `todo` is a typed hole, a `language/core` macro over the core primitive `meta.hole(T)`, R-267, which
      stands for a value of any expected type and traps with kind `hole`, R-121, if reached; no keyword. `todo` stands
      for any expression and takes the type its place demands, so a function whose body is not written yet is `{ todo;
      }`. A program with holes checks and runs. `nya query holes` lists every hole with a stable id, `<symbol>#<index>`,
      its expected type, the names in scope with their types, the predicates that bind it, R-154, and the `#test`s whose
      call graph reaches it, in every output format of R-336: under `json` one `hole` event per hole with `id`, `type`,
      `scope`, a list of `{name, type}`, `predicates`, `tests` and `span`, and in `human` one block per hole headed by
      its id, and the language server shows the same on hover. A build in the mode `release` and `nya fix` refuse a
      program with holes. So a person writes the types, predicates and tests, and the bodies can be filled by anyone, a
      person or a tool, checked by the compiler and the tests. Beside it `language/core` declares two macros that return
      `noreturn`, so each fits any place, and that trap in every build, release included, never assumed away:
      `unreachable` for a path the author knows cannot run, trap kind `unreachable`, and `unimplemented` for a path
      deliberately not supported, trap kind `unimplemented`, which release builds keep and `nya query holes` does not
      list. `meta.trap(kind, message) -> noreturn`, the core primitive beside `meta.hole`, traps with any kind of R-121,
      so `std` code reports a full arena as `out_of_memory`, as `types.traverse` and `parse.many` do. All three macros
      take an optional message, an f-string, `unreachable(f"state {state} after close")`, printed in the crash report
      with the call site, R-063, R-209.

### Parameters and defaults

A parameter states its type and nothing else; what must hold of it is a `requires` entry, R-084. Defaults replace named
arguments and C's call site macros. A function with many knobs takes an options struct instead.

```nya
const Entity.heal := fn(entity: *mut Entity, amount: u32 = HEALTH_MAX - entity.health) {
    entity.health += amount;
};

const warn := fn(message: String, site: meta.Location = meta.caller()) {
    log.warn(f"{site.file}:{site.line}: {message}");
};

player.heal(5);
player.heal();
warn("low health");
```

- [ ] **R-063** Only a trailing parameter may have a default, `amount: u32 = HEALTH_MAX - entity.health`, and a call may
      leave out any run of trailing defaulted parameters. A default is evaluated at the call site on every call, may
      read the parameters before it and resolves other names where the function is declared. It reads a parameter as the
      body does, the value its argument gave, or its own default where that was left out: each is evaluated once, in its
      place, R-326, however many defaults read it, and what a later argument writes does not change it. A mistake in a
      default, a check that reads only constants and compile time parameters and fails included, R-121, is the
      declaration's, reported once there and at no call; one that only an instance has names the instance, R-143. A trap
      of the default's own operations names the call, R-121. The default belongs to the declaration, not the function
      type, so a function value takes every argument.
      `site: meta.Location = meta.caller()` is the call site, its file, line and column and the function it stands in;
      `!`, error chains and per call site arena attribution use it. An operator function may take defaulted parameters
      after its operands: an operator use leaves them to their defaults, and a call by name, `(_!)(result)`, may pass
      them, R-036. A default is part of the signature for R-016, so editing one rechecks the callers. There are no named
      arguments: a function with many knobs takes an options struct with defaults, R-117. `meta.caller()` stands only as
      a whole default, and anywhere else it is a compile error. It is the location of the call as written: through `|>`
      the pipeline step, R-218, for an operator its symbol, for an implicit conversion its wrap site, R-120, the `!`
      where the conversion serves its early return, and inside a macro's expansion the macro's call, R-255. A defaulted
      parameter may follow a variadic one, R-209, and is then never passed: `fn(values: ..$Values, site: meta.Location =
      meta.caller())`. A name in a call's argument list, `greet("ada", greeting = "hi")`, is one error at that name
      saying nya has no named arguments, with a help suggesting an options struct, R-117.
- [ ] ~~**R-203** A parameter marked `@lazy` takes its argument unevaluated.~~ Dropped 2026-12-19: closures bounded by a
      call, `x: meta.Expression`, R-251, and macros, R-255, already delay an argument; `std/log`'s calls are macros
      that skip a dropped record's values, R-265. Since 2026-12-20 a template's operand typed `meta.Code` is lazy,
      spliced as a tree, R-268, which covers what `@lazy` was for, and `@lazy` stays out.

### Generic parameters

Generics are compile time parameters of a type constructor or a function, as in Jai. A call never names a bound type;
the argument types bind it. The shapes a parameter must meet stand in `requires`. A type constructor is a compile time
function from types to a type, and a value like any function: `Option` has type `fn(T: type) -> type`, passes as an
argument, binds a constant and composes. Any function returning `type` is one, so a monad applied to an object is a
call, `const Lift := fn(M: fn(T: type) -> type, A: type) -> type { return M(A); };` makes `Lift(Option, u32)` the type
`?u32`, `Result(_, E)` leaves a parameter open, R-374, and `Option.pure(3)` builds a value through what `Option`
attaches to meet `Monad`, R-373, R-375.

```nya
const Stack := struct(T: type, capacity: u64) {
    items: T[capacity] = .{};
    count: u64 = 0;
} requires capacity > 0 and count <= capacity;

const Stack.push := fn(stack: *mut Stack($T, $capacity), item: T)
requires stack.count < capacity
{
    stack.items[stack.count] = item;
    stack.count += 1;
};
```

- [ ] **R-051** Generics are parameters, as in Jai: `struct(...)`, `union(...)` and `distinct(...)` take parameters as a
      function does, and the type is generic over them. `const Stack := struct(T: type, capacity: u64) { ... };` and
      `const Shape := union(T: type) { ... };` declare generic types, and `Stack(u32, 16)` and `Shape(f32)` are
      instances. A parameter of a type is known at compile time. A function parameter prefixed `$` is known at compile
      time, `$count: u64` or `$label: String`, and `$T` inside a parameter's type, `Slice(*$T)` or `*mut Stack($T,
      $capacity)`, binds `T` from the argument's type, so a call never names it. A list literal, R-280, has no type yet:
      given for a parameter `Array($T, $count)`, also written `String[$count]`, it binds `$count` to its number of
      elements, as `T[_]` does, R-277, and `$T`, where that is free too, to the one type of its elements, an untyped
      literal last, R-261. The empty `.{}` binds `$count` to 0 and no `$T`, which is then bound as any other `$` is that
      no argument binds, or is an error at the call. A literal that names fields is no list and binds neither. This
      holds for an `Array` taken by value; for a `Slice` parameter R-280 stands, so a list holding a run time value
      stays an error there. The bound type's shape is a `requires` entry, `requires T: Ordered`, R-084. A `$` parameter
      the arguments leave free binds from the type expected where the call stands, R-120, so `.none` and a
      `from_residual` take theirs from the return type. Each distinct set of compile time arguments instantiates the
      declaration once. A function parameter of type `type` or `scope` is known at compile time without `$`, since such
      values exist only then, R-071, R-238. So `fn(T: type)` and `fn(s: scope)` are the one spelling each, and `$T:
      type` and `$s: scope` are errors whose fix drops the `$`.
- [ ] **R-052** A generic type's `requires` clause trails its body, R-240,
      `struct(T: type, n: u64) { ... } requires T: Ordered and n > 0;`, lists what the parameters must be, R-084, and a
      use whose arguments fail it is an error naming the entry. A `distinct(...)` predicate may read its parameters and
      `value` together, `distinct(minimum: u32, maximum: u32) u32 requires minimum <= value and value <= maximum`,
      R-154.
- [ ] **R-048** A generic type's parameters need not appear in its layout, so `Id(Texture)` and `Id(Mesh)` are different
      types over the same `u32`. Such a phantom parameter, a `type` no field reads, is how a struct or a distinct type
      is told apart by a marker type, `Money(Euro)` from `Money(Dollar)`, R-033, at no run time cost.


### Function literals and closures

A literal names what it captures, so a reader sees every local it touches. A run time function value is a closure bound
to one call, a named function, a literal without captures or a `c_fn`, so the call graph stays exact. A literal in a
typed place drops its types.

```nya
const Slice.sort_by_health := fn(entities: Slice(*mut Entity)) {
    slice.sort_by(entities, fn(left, right) left.health < right.health);
};

const Slice.wounded_health := fn(entities: Slice(*Entity), threshold: u32) -> u32 {
    return entities
        |> iter.filter(fn[threshold](entity) entity.health < threshold)
        |> iter.map(fn(entity) entity.health)
        |> iter.sum();
};
```

- [ ] **R-053** A function literal captures only what its capture list names,
      `fn[threshold, mut total](left: *Entity) -> b8`, the same list as a block's, R-066: a name captures by value, a
      `mut` name captures by pointer and may be written. A literal known at compile time, a constant's or a `$`
      argument's, folds to a direct call instantiated in place, and a constant's literal captures nothing. A `$`
      function parameter accepts a literal that captures run time locals: its code is known at compile time, so the
      callee is instantiated in place at the call, the captures read and written as the caller's own locals, and it
      never becomes a closure object. A `$` parameter instantiates its callee once per literal, shared by every call
      passing the same literal on, so a literal passed through two calls in each of 8 layers makes 13 instances, never
      2^8 copies, and inlining is the backend's choice. A literal with captures passed at run time to a parameter
      without `$` is a closure, and its environment, the captures, lives no longer than the call or the `thread.group`
      it was passed into. Every value of an `fn(...)` type is two words, the address of its code and that of its
      environment, null where the code reads none, so a closure and a named function are called alike; a direct call
      passes no environment, and a `c_fn` is one address, R-201. A literal with captures stands only directly as a call
      argument, a rule of syntax; a callee that keeps the closure past that call is a bug that simulation and fuzzing
      find, as for any pointer kept too long, R-188. Every other function value at run time is a registry callback,
      whose call reaches every function named, and every literal without captures written, as a value of its type,
      R-263, or a `c_fn`, R-201. So every call is direct, a closure call whose targets are the literals passed at that
      parameter, a registry call whose possible targets are the functions and literals that are values of its type, or
      a call from C into a `@c_export` root, and the call graph is exact.
- [ ] **R-219** A function literal passed where the parameter states its signature may leave out its parameter and
      return types, and a body of one expression drops its braces: `fn(hit) hit.id`. Such a braceless literal stands
      only as a call argument, as the right side of `=` or `:=`, a field's initializer in a struct literal among them,
      or after `return`, and anywhere else it is parenthesised or braced, `port >>- (fn(value) Option.pure(value + 1))`,
      R-375. The body then runs to the `,` or `)` that ends the argument, the `,` or `}` that ends the field, or the `;`
      that ends the statement, and the literal states no return type, so `->` never meets a bare body. A function type
      is the last operand of its chain, and in a form, R-270, it stands in parentheses, `if T == (fn(a: u32) -> u32) {
      ... }`, since its `{` would read as a body. A longer body keeps its braces and ends in `return`, as any function's
      does. Its captures stay explicit, R-053: `fn[threshold](entity) entity.health > threshold`. A literal whose types
      cannot be taken from its place states them. At an overloaded callee such a literal is a postponed argument, R-313:
      the other arguments choose the candidate, and its types come from that one.

### Recursion and bounds

Every unbounded place in a program is either marked or listed. Recursion states how deep it goes, and a `while` how
often it loops; a `tail` call reuses its frame and needs no bound. With frame sizes known, the build prints each
thread's stack depth.

```nya
const Expr.evaluate := fn(expr: *Expr) -> f64
limit depth TREE_DEPTH_MAX
{
    return switch *expr {
        case .number(value): value;
        case .negate(inner): -inner.evaluate();
        case .add(.{ left, right }): left.evaluate() + right.evaluate();
        case .multiply(.{ left, right }): left.evaluate() * right.evaluate();
    };
};

const triangle := fn(count: u64, total: u64) -> u64 {
    if count == 0 {
        return total;
    }
    return tail triangle(count - 1, total + count);
};

let mut remaining: u32 = 10;
while remaining > 0 limit iterations QUEUE_COUNT_MAX {
    remaining -= 1;
}
```

- [ ] **R-054** A function may call itself, directly or through others. A function on a cycle of the exact call graph,
      R-053, states `limit depth N`, how many of its calls may be live at once; without one, R-067 warns. A type
      constructor may name its own result, `next: ?*List(T)`, which returns the type being built. Frame sizes and limits
      are known, so `nya build` prints the maximum stack depth of every thread entry, or names the unbounded cycle that
      leaves it open: under `-format json` one `stack` event per thread entry, `{entry, bytes, frames}`, or
      `{entry, unbounded}` listing the cycle's symbols, R-336, and in `human` one line per entry,
      `stack: <entry> <bytes> bytes`.
- [ ] **R-067** `limit` is the clause of bounds, the sibling of `requires`, R-240, and stands where it does:
      `limit depth N` on a function, how many of its calls may be live at once, R-054, and on a type constructor, how
      deep its instantiations may nest, 64 without one, R-311; `limit calls N`, how many times it may be called in one
      run, `limit calls 1` for a setup that must run once; and `limit iterations N` on the core `loop`, R-267, which
      counts the back edges the loop takes, a `continue` included, and traps at the N+1th, so a `while` whose body runs
      N times passes, which the prelude's `while` hands its clause, R-275,
      `while running limit iterations FRAMES_MAX { ... }`. Entries join with `and`, on the line after the `requires`
      clause where both stand. The counters of `limit calls` count per process, `Atomic` counters in `std/context`'s one
      process record, reset for each test and each `sim.run`, so `limit calls 1` traps on a second worker's call;
      `limit depth` counts per thread. Passing a bound traps with kind `limit` at the operation that passed it, R-121,
      naming the entry, and `limit none` says on purpose that there is none, as for the one event loop. A recursive
      function without a clause compiles with a warning, R-144. A `while` without one hands `limit none` to `loop`, and
      a bare `loop` without one means `limit none`; a `std/check` check, R-246, finds both, the `while` by its
      desugaring identity, R-272, and warns at the `while` or `loop` as written, in every program, whether or not it
      imports `std/check` itself, R-246, so every unbounded place is either marked or listed.
- [ ] **R-390** `return tail step(rest, total);` is a guaranteed tail call: the callee takes over the caller's frame, so
      a loop written as recursion runs in constant stack. `tail` is a `language/core` template, `(tail _)`, R-268, over
      one core primitive, `meta.tail_call`, R-267, which marks the call it wraps and stands only as a `return` operand;
      its leading word is reserved as `if`'s is, R-270. A `tail` that cannot take over the frame is a compile error
      naming the reason: an operand that is not a call; a callee of another convention, a `@c_import`, `@c_export` or
      `@interrupt` function, R-315; a `defer` or `with` live at the `return`, R-056, a `defer` counting as live unless
      its statement is a call whose arguments call nothing and whose instance has an empty body once R-197 has dropped
      the sides that are constantly false, so the one a `for` writes over a walk without `end`, R-194, is not, while the
      one over an adapter of `std/iter` that holds another walk, R-217, is, also where that walk has no `end`, since the
      adapter has one to pass on; a `requires` entry on the caller's named return, R-319, which runs after the call; a
      callee whose parameter types and return type differ from the caller's, so no conversion of R-279 runs at the
      return; or an argument expression that takes `&` or `&mut` of a local or parameter of the caller, slices an array
      the frame holds, a by-value array local or parameter, while slicing a `Slice` or a pointer is allowed, decided
      from the operand's type, passes one as a `*T` operand or receiver, R-185, R-192, or reads a `mut` capture. The
      check reads the argument expressions alone; a pointer into the caller's frame that reaches the callee another way,
      a local holding `&x` or a struct field, is a pointer whose target's lifetime ended, R-325, R-327, which
      AddressSanitizer and the reference mode find. These rules hold on every target, so `tail` compiles everywhere or
      nowhere. An aggregate argument is written over the bytes of the parameter at its position, once all arguments are
      evaluated and read, so `return tail step(b, a);` swaps the two and no argument points into the released frame;
      those bytes are the callee's to write, since every other call passes bytes that nothing else reads, and equal
      parameter types make them large enough. A function's call to itself standing as a `return` operand without `tail`
      is a tail call too when it meets every rule above, in every build mode and executor, so `debug` and `release` use
      the same stack; `tail` makes it a promise that fails the build, and a call through other functions needs `tail` to
      reuse its frame, since whether a call closes a cycle is the whole program's, not its function's. A cycle of the
      call graph every edge of which is a tail call needs no `limit depth`, R-054, and the stack report counts it as one
      frame, its largest; a cycle with one ordinary edge still states its depth, so a self call that stops meeting a
      rule, by a new `defer`, a `&local` argument or a changed signature, falls under R-054's warning, which names the
      call and the rule it breaks. The interpreter and the bytecode replace the frame too, so compile time code recurses
      through `tail` in constant stack, R-070, and a crash report, R-208, shows the cycle as its current frame, marked
      as one that replaced its callers on the cycle. No other call reuses its frame: the backend makes no tail call of
      its own, so every live call keeps its frame for the crash report.
- [ ] ~~**R-055** `requires` and `ensures` clauses in a signature are proven at compile time, R-152, and cost nothing at
      run time.~~ Dropped with the proofs, R-150: a function checks what it needs with `assert`, R-121, and since
      2026-12-22 what it returns with a `requires` entry naming its return, R-319.
- [ ] ~~**R-104** `old(expression)` inside `ensures` is the expression's value when the function was entered.~~ Dropped
      with the proofs, R-150.

### Cleanup and resources

Cleanup is explicit: `defer` states it once, and the leak checker reports what nobody destroyed. Nothing runs at the end
of a scope unless the code says so.

```nya
const log_open := fn(path: String) -> Result(file.File, error.Error) {
    let mut log_file := file.File.create(path)!;
    defer(.error) log_file.close();

    log_file.write("nya lang tour\n")!;
    return log_file;
};

const Socket := struct {
    handle: u32;
};

const Socket.create := fn(handle: u32) -> Socket {
    return .{ handle };
};

// The leak checker reports a `Socket` that no call of this function released, R-318.
#resource.Release
const Socket.close := fn(socket: *mut Socket) {
    log.debug(f"socket {socket.handle} closed");
};
```

- [ ] **R-056** `defer` runs its statement when the enclosing block exits, on every path. Defers run last in, first out,
      each statement evaluated when the block exits, not when it is written. A `return` builds its value, and the
      `from_residual` of a `!` or `?` with it, before the defers run, so `defer(.error)` tests that value and nothing
      replaces it; a `defer` in a loop body runs at each iteration's exit, `break` and `continue` included. Inside a
      deferred statement `return`, `!`, `?` and a `break` or `continue` that would leave it, with a label or without,
      are compile errors, while one of a loop inside it is legal, and a failure there is handled or dropped with `_ =`,
      R-064, `defer _ = log_file.flush();`. A single statement is written without a block, `defer sdl.SDL_Quit();`, and
      `defer { ... }` holds two or more, with no `;` after it, R-027. A trap runs no defer, and a deferred statement
      that traps leaves the block's later defers unrun. `with` is a `defer`, R-200, so its restore takes its place in
      this order. `defer(.error)` runs it only when the block exits by returning a value whose type meets
      `language/core`'s shape `Fallible`, `is_failure: fn(value: *Self) -> b8`, and for which it returns `true`, the
      cleanup of a half-built value. `language/core` attaches it to `Result` (`.error`, R-035), `Option` (`.none`) and
      `Branch` (`.stop`). `defer(.success)` runs it only when the block exits any other way, a commit only a clean exit
      makes. A `defer(.error)` or `defer(.success)` in a function whose return type is not `Fallible` is a compile
      error. The parentheses hold the parameter as everywhere, R-221. A deferred statement runs at each exit, so nested
      `defer`s multiply; a function whose deferred statements lower to more than 2^18 rows together is `N0051` at its
      name.
- [ ] ~~**R-062** A type marked `@must_destroy(function)` is moved, never copied, and a path that drops one is a compile
      error.~~ Dropped 2026-12-19: a forgotten destroy and a use after move are found by simulation and the leak
      checker, R-188, not by the compiler. Nothing destroys a value implicitly at the end of a scope.

## Arrays, slices and loops

### Arrays and slices

Arrays, slices and dynamic arrays are library types over a few compiler primitives. An array is a value with its length
in its type, a slice a pointer and a count, and both are bounds checked in every build through their index operators.
The type names are shorthands `language/core` declares, read in index order.

```nya
// Three rows of four, through `type.(_[_][_])`: sizes in index order, read `GRID[row][column]`.
const GRID := u8[3][4].{
    .{ '.', '.', '.', '.' },
    .{ '.', '#', '.', '.' },
    .{ '.', '.', '.', '.' },
};

const values_sum := fn(values: Slice(*u32)) -> u64 {
    let mut total: u64 = 0;
    for value in values {
        total += value;
    }
    return total;
};

let mut fixed := u32[5].{ 5, 3, 9, 1, 7 };
for index in 0 .. fixed.count {
    fixed[index] += 1;
}
values_sum(fixed[..]);
values_sum(fixed[1 .. 4]);
```

```nya
// Trimmed from `language/core`.
pub const Array := struct(T: type, count: u64) {
    items: meta.storage(T, count);
};

pub const Slice := struct(P: type) {
    start: P = meta.dangling(P);
    count: meta.Count = 0;
};

// Any integer indexes; a negative one fails the bound like one past the end.
pub const Array.(_[_]) := fn(array: *Array($T, $count), index: $I) -> *T
requires T != b1 and I: Integer
{
    let at := index.offset();
    switch at < count {
        case true: {};
        case false: meta.trap(.bounds, "index out of bounds");
    }
    return meta.element(meta.storage_start(&array.items), at);
};

pub const Array.(_[_]) := fn(array: *mut Array($T, $count), index: $I) -> *mut T
requires T != b1 and I: Integer
{ ... };

@precedence(.range)
pub const (_ .. _) := fn(start: $T, end: T) -> Range(T)
requires T: Addable
{
    return .{ start, end };
};

@precedence(.range)
pub const (_ ..= _) := fn(start: $T, end: T) -> RangeInclusive(T)
requires T: Addable
{
    return .{ start, end };
};
```

- [ ] ~~**R-114** `[T; N]` is an array of `N` elements, a value, and `[T; _]` takes `N` from its literal; arrays nest,
      `[[Tile; 4]; 3]`.~~ Dropped 2026-12-20: arrays and slices are `language/core` types, R-277, indexing and slicing
      are their operators, R-278, and a slice literal is the type's literal hook, R-280. `.{ a, b }` of run time values
      where a slice is expected no longer builds a frame slice: a slice literal is constant data, and a slice of locals
      is `slice.of_one(&value)` or a local array sliced, `values[..]`. "An index is a `u64`" moved to R-278.
- [ ] **R-277** Arrays, slices and dynamic arrays are library types, never compiler ones. `language/core` declares
      `Array := struct(T: type, count: u64) { items: meta.storage(T, count); }` over the compiler's `meta.storage(T,
      count)`, room for `count` values of `T` aligned as `T`, and its first element `meta.storage_start`. Reading a slot
      of `meta.storage` before it was written is an error in every executor: at compile time, where
      `push_uninitialized`, R-328, on an arena of the evaluation gives such a slot, the interpreter's initialization
      mask names the read, and at run time, where checks are on, a mask of written slots beside the storage traps with
      kind `uninitialized`, R-121; where checks are off the backend emits LLVM's `freeze` on loads from it, so such a
      read yields some fixed value, never `undef`, which a test at P6 reads from `-compiler_dump llvm`;
      `meta.element(pointer, index)` steps a `*T` or `*mut T` by whole elements, unchecked, and `std`'s index operators
      check with `meta.trap(.bounds, ...)`, never `assert`, so the check survives `checks = .off`, R-121; and
      `meta.dangling(P)` is an aligned pointer that is never read. A type's parameters read as fields, so `fixed.count`
      is an array's length, and a field named like one of its type's parameters is a compile error. `Slice(P)`,
      `requires meta.kind(P) is .pointer`, holds `start: P = meta.dangling(P)` and `count: meta.Count = 0`, R-012, and
      its pointer type says whether it writes: `Slice(*T)` reads, `Slice(*mut T)` writes, R-047, and its default `.{}`
      is the empty slice. `std/slice` declares `of_one(value)`, a slice of count 1 over one pointer, reading or writing
      as that pointer: `of_one(value: *$T) -> Slice(*T)` and `of_one(value: *mut $T) -> Slice(*mut T)`.
      `list.DynamicArray(T)`, in imported `std/list`, holds the allocator it was created with, `allocator: ?*mut
      arena.Arena`: `.create(memory)` names it, and `.{}` captures `context.allocator` at its first growth, never
      `context.temporary`, R-200, so a push under another allocator still grows from the first; every `std` container
      holds its allocator the same way, R-193. A push returns a `Result` the caller unwraps, R-035, `push` giving
      `Result(Index(T), E)`, R-379. `list.Fixed(T, N)` holds up to `N` values inline with no allocator; `push` returns
      `Result(void, union { full; })` and `pop` a `?T`. `list.Fixed` holds `count: u64`, the values held, and a
      `DynamicArray` reads its count as `.items.count`: a container whose count is stored reads it as a field, as a
      slice does, and only a count that is computed is a call, a `flags(E)` set's `count()`, R-204, and `iter.count()`.
      Every `std/list` container attaches `walk`, yielding `*T`, or `*mut T` over a `*mut` container, R-194, and a
      container changed during its own walk traps with kind `assert` at the walk's `for`, R-121. Three type shorthands
      are prefix and postfix operators on types, `language/core`'s, R-034: `?T` is `Option(T)`, `T[N]` is `Array(T, N)`,
      `T[_]` taking `N` from its literal, and `T[]` is `list.DynamicArray(T)` without the import. `_` infers a length
      only in a type; `xs[_]` in a body is a compile error saying so, whose help offers `todo`, the one hole, R-216. A
      postfix operator binds tighter than a prefix one, in types as in values, beside the fixity rule of R-257 and the
      groups of R-269: `*Entity[8]` points to an `Entity[8]`, `(*Entity)[8]` is eight pointers and `?Entity[]` an
      optional dynamic array. Composite names, R-270, nest sizes in index order up to four: `u8[3][4]` is three rows of
      four, read `grid[row][column]`, and `(u8[3])[4]` four rows of `u8[3]`; a fifth index is an error.
      `meta.storage(b1, count)` is packed, one bit a slot from bit 0 of its first `u64` word, and has no
      `meta.storage_start`; `language/core` reads and writes it through the primitives `meta.storage_bit(storage:
      *meta.storage(b1, $count), index: u64) -> b1` and `meta.storage_bit_set(storage: *mut meta.storage(b1, $count),
      index: u64, value: b1)`, called as `meta.storage_start` is, `meta.storage_bit(&flags.items, 3)`, so `Array(b1, N)`
      attaches a reading `(_[_])` returning `b1` and the assignment `(_[_] = _)`, R-278, and has no `Slice`, R-239.
- [ ] **R-278** Indexing is a place, as a field is, wherever `(_[_])` returns a pointer: `xs[i]` is the place
      `*(_[_])(xs, i)`, of type `T`, so `let x := xs[i];` copies the element, `&xs[i]` and `&mut xs[i]` give the
      pointer, and writing needs a `mut` place, `grid[row][column] = tile`. `language/core`'s `(_[_])` returns `*T` or
      `*mut T`, so `std` writes indexing as any other operator, and the bindings of `for` stay pointers, R-194. An index
      operator returning a value, a map's `?V`, R-193, or a `Board`'s `Tile`, is a value, never a place, and writing
      through it needs the assignment shape below. Each index has a reading and a writing overload that differ only in
      what they return, and the place picks, R-282: a write, or a parameter of type `*mut T` or `Slice(*mut T)`, takes
      the writing one, which needs a `*mut` receiver; anything else reads, so `let view := values[..];` is a `Slice(*T)`
      even on a `let mut` array. A write through a `let` array, or passing one where the place picks the writing
      overload, is one error, "`values` must be `let mut`", at the array's name, never a list of candidates. The
      assignment shape `(_[_] = _)` takes only the rightmost index, and its left side resolves on its own as a place:
      where the family declares it, `m[k] = v` calls it, and otherwise `a[i] = v` writes through the writing `(_[_])`;
      on a map of maps `m[a][b] = v` is R-193's error, "`m[a]` is `?V`, not a place", since `m[a]` is a value.
      `language/core`'s index operators take any integer type, `$I: Integer`: the bound `0 <= i and i < count` lowers to
      one unsigned compare after a sign extension, and a negative index fails it as one past the end does, which a test
      reads from `-compiler_dump llvm` in `release`, so `for i in 0 .. 4 { xs[i] }` and `grid[y][x]` over `s32`
      coordinates need no conversion. A hole as an index, `values[_]`, is a `meta.Count`, R-012. `language/core`
      declares `(_ .. _) := fn(start: $T, end: T) -> Range(T) requires T: Addable`, the open forms `(_ ..)`, a
      `RangeFrom(T)`, which holds a start alone and walks until its type has no next value, an `overflow` trap, `(..
      _)`, a `Range(T)` from 0 and so over an `Integer` alone, and `(..)`, a `RangeFull`, which indexes and does not
      walk, and `(_ ..= _)`, a `RangeInclusive(T)` whose end is in it, so `0 ..= 255` fits a `u8`, all in the `range`
      group, R-269; float and vector ranges are bounds, `math.remap(x, 0 .. 1, -60 .. 0)`, and slicing is indexing with
      a range of an integer type, R-236. Start, end and range share one `T`, and bare literals are `s32`, R-261, only
      when nothing else decides, so `0 .. fixed.count` is a `Range(u64)` and `0 .. 4` a `Range(s32)`. `values[..]`,
      `values[1..]`, `values[..3]` and `values[1 .. 3]` are ordinary index calls, bounds checked, R-121. A range whose
      start is past its end traps with kind `bounds` when it indexes, `values[3 .. 2]` and `values[3 ..= 2]` alike, and
      gives nothing when it is walked. `values[0 ..= -1]` is such a range; an empty run is `values[start .. start]`.
      `Range(T)` and `RangeInclusive(T)` take any `T`; the operators that build them state what they need, so a library
      builds a range of its own type with its own `(_ .. _)`, R-379.

### Loops, iterators and pipelines

`for` has one mechanism: the walked value's attached `walk` returns an iterator, and `next` drives it inside the
compiler's one `loop`. `if`, `while`, `for` and ranges are `std`'s, not syntax. A pipeline and its hand-written loop
compile to the same code, so either may replace the other.

```nya
for value in &mut fixed {
    *value *= 2;
}

// `GRID` is a constant, yet `for` stays a run time loop; only `unroll for` unrolls.
let mut open_rows: u32 = 0;
for row in GRID {
    for tile in row {
        if tile == '#' {
            continue row;
        }
    }
    open_rows += 1;
}

let mut polls: u32 = 0;
for:outer _ in 0 .. 4 {
    while true limit none {
        polls += 1;
        if polls % 3 == 0 {
            break outer;
        }
    }
}
```

```nya
// Trimmed from `language/core`: the walk is what the walked value's `walk` returns, and the loop's label is fresh.
pub const (for _ in _ {_}) := fn($binding: meta.Pattern, walked: $T, $body: meta.LoopBody) -> meta.Code {
    return quote {
        let mut walk := $walked.walk();
        defer walk_end(&mut walk); // `walk.end()` where the walk's type attaches `end`, else nothing, R-194
        loop limit none {
            switch walk.next() {
                case .some($binding): $body;
                case .none: break;
            }
        }
    };
};

const TreeNode.walk := fn(root: *TreeNode) -> NodeWalk {
    let mut walk := NodeWalk.{ count = 1 };
    walk.pending[0] = root;
    return walk;
};

for (place, entity) in ROSTER[..] |> iter.enumerate() {
    io.print_fields("place", .{ place, name = entity.name });
}
party.retain(fn(entity) entity.health >= 20);
let nodes := root.walk() |> iter.count();
```

- [x] **R-059** `for` walks any value whose type attaches `walk`, R-185, R-194: a range, a slice, an array, a `String`,
      a tree. It is the prelude template `(for _ in _ {_})`, R-275, over `walk` and `next` in a core `loop`, R-267, and
      an iterator's own `walk` returns itself. `a .. b` is no syntax of the language: `language/core` declares `(_ ..
      _)` over every `Addable` type, the numbers and the vectors, returning a `Range(T)` that walks where `T` is an
      integer, and `'a' ..= 'z'` builds a `RangeInclusive(char)` that walks too, R-108, R-278, so `for index in 0 ..
      count` and `for value in values` are the same mechanism. `while condition` loops, bounded by its `limit` clause or
      listed by the check, R-067. `break` and `continue` act on the innermost loop.
- [x] **R-230** `break name;` and `continue name;` name the loop by its loop variable, `for row in grid { for cell in
      row { if cell is .wall { continue row; } } }`; a loop without one is named by a label, `for:outer _ in 0 .. n`. A
      bare `break` and `continue` act on the innermost loop, and a name that several enclosing loops have means the
      innermost of them. A `while` has no loop variable and is named only by a label, `while:retry pending > 0`, and so
      is a `while let`, whose label stands before its `let`, `while:jobs let .some(job) := queue.next()`. The forms are
      the templates `(for:_ _ in _ {_})`, `(while:_ _ {_})`, `(while:_ _ limit _ {_})`, `(while:_ let _ := _ {_})` and
      `(while:_ let _ := _ limit _ {_})`, and each `while` form with a guard, `(while:_ _ and _ {_})` and `(while:_ let
      _ := _ and _ {_})`, with and without a `limit`, over a labelled `loop`, R-284, R-275; a tuple binding labels
      nothing. A form a program declares takes a label the same way, behind its first word: `(retry:_ _ {_})` beside
      `(retry _ {_})`, used as `retry:upload 3 { ... break upload; }`, and `unroll for:fields field in meta.fields(T) {
      ... }` is the prelude's `(unroll for:_ _ in _ {_})`. A template names its loop by the label it was given,
      `loop:$label { ... }`, the operand after the `:` of its pattern, typed `meta.Code`, R-268; a `$` label stands only
      inside a `quote` and is an error anywhere else.
- [ ] **R-231** Containers offer `retain(fn(entry) -> b8)`, which drops the entries the predicate rejects in one pass,
      and the body of a walk over a handle pool, R-187, may free any value of it, the one the walk is on included: the
      free takes effect at once, and the slot is not reused before the walk moves on or ends. Removing from any other
      container during its own walk traps through an `assert` in the container's `next`, kind `assert`, R-121, which
      simulation and fuzzing drive; the compiler checks nothing here.
- [ ] **R-194** An iterator is any value with `next` attached, `const S.next: fn(state: *mut S) -> ?T`, R-185.
      `for entry in value` calls the `walk` attached to the value's type, R-185, which returns the iterator, then
      calls `next` until it returns `.none`; an iterator type attaches its own `walk` too, which returns the iterator
      itself. A walk that holds something may attach `end: fn(walk: *mut Self)`, and a `for` calls it once whenever the
      loop is left: by its natural end, `break`, `continue` or `break` of an outer loop, `return`, `!` or `?`. It runs
      after the body's own defers, R-056, and after a returned value is built; a trap does not run it. The `for` ends
      the walk it holds, the value `walk` returned, so an iterator given to a `for` is handed over, written `walk` or
      `&mut walk`, and the caller does not end it as well. Only where the type's own `walk` returns a pointer, `*mut S`,
      does the walk stay its owner's, and the `for` does not end it. On a type that attaches `next` the name `end` has
      this meaning alone, and an `end` of another signature is an error at the `for`. It counts where the scope that
      declares the walk's type attaches it, so one a user's scope attaches to a foreign walk is not called, unlike
      `walk`. Code that calls `next` by hand writes `defer walk.end();`. `walk` is looked up where the `for` is written,
      R-271, so an attachment the user's scope declares is found. So a map yields its entries, a set its members, a
      handle pool its live values, R-187, a tree its nodes through a walk that keeps its own stack, and ranges, slices,
      arrays and `String`s, which are no iterators themselves, attach `walk`, so `std/iter` takes them too, R-059. A
      slice's walk yields a pointer to each element, read as the value where one is wanted, R-283; over a `*mut`
      container the entries are `*mut`. Arrays and `DynamicArray` attach `walk` over both `*T` and `*mut T`, and a `mut`
      place picks the `*mut` one, so `for cell in grid { *cell = 0; }` over a `let mut` array writes it, R-268. For a
      walk without `end` the loop compiles to the same code as `while let .some(entry) := walk.next() { ... }`.
- [ ] **R-217** A library, `std/iter`, not the language: it composes iterators, and a composed pipeline and the loop
      written out by hand compile to the same code, so high level logic reads as functions over data and low level logic
      as loops, and either rewrites into the other where it reads better. Adapters return iterators: `map`, `filter`,
      `filter_map`, `flat_map`, `enumerate`, `zip`, `chain`, `take`, `skip`, `take_while`, `skip_while`, `step`,
      `reverse`, `chunks`, `windows`, `scan`. Consumers end a pipeline: `count`, `sum`, `product`, `fold`, `reduce`,
      `any`, `all`, `find`, `first`, `last`, `position`, `min`, `max`, `min_by`, `max_by`, `for_each`, and the consumers
      given an arena, `collect(memory)` into a slice, `counts(memory)` and `group(memory, key)` into a `Map`, the only
      ones that allocate, each returning a `Result` that fails when the arena is full, taking the arena as `memory: *mut
      arena.Arena` and failing with `arena.OutOfMemory`, R-188. The adapters take Rust's shapes: `zip(other)` yields a
      tuple `(a, b)` and stops at the shorter; `windows(n)` and `chunks(n)` yield `Slice(*T)`, the last chunk shorter;
      `step(n)` yields every `n`th entry from the first; `scan(start, fn(state: *mut S, entry) -> ?U)` yields until the
      function gives `.none`; `flat_map(fn(entry) -> W)` takes a `W` that attaches `walk`; and `filter_map(fn(entry) ->
      ?U)` keeps the payloads. The consumers too: `fold`, `iter.fold(walked: $T, initial: $A, $combine: fn(total: A,
      item: ItemOf(T)) -> A) -> A`, `ItemOf(T)` being the `Item` of the iterator that `T`'s `walk` returns, called
      `lanes[..] |> iter.fold(u32.(0), fn(total, lane) total + lane)`; `reduce(fn(total, entry) -> T) -> ?T`, `.none`
      for an empty walk; `min_by(fn(entry) -> K)` and `max_by(fn(entry) -> K)` over an `Ordered` key, R-110, each
      returning `?T`, the first of equal keys; `first()` and `last()`, each a `?T`, `.none` for an empty walk; and
      `for_each(fn(entry))`. `counts(memory) -> Result(map.Map(T, u64), arena.OutOfMemory)` is keyed by the entry and
      `group(memory, fn(entry) -> K) -> Result(map.Map(K, Slice(*T)), arena.OutOfMemory)` groups in first-seen order,
      which `map.Map` keeps, R-226; each is read by `m[k]`, a `?V`, R-193. Every function argument is a `$` function
      literal, R-053, instantiated in place even when it captures run time locals, `iter.filter(fn[threshold](entity)
      entity.health > threshold)`: no closure object, no indirect call, no allocation, and the debugger steps into the
      literal as into a loop body. Nothing runs until a consumer or a `for` pulls, and the adapters hold no memory of
      their own. Every adapter that holds a walk attaches `end`, R-194, and hands it on to that walk, and a consumer
      ends the walk it was given by value. An adapter's walk outlives the call that makes it, so an argument whose
      `walk` takes its own address, an array, a `list.DynamicArray` or a map, is passed as `&value` or as a slice,
      `lanes[..] |> iter.map(...)`; by value it is an error at the call that says so, and so is such a container
      returned by the function of `flat_map`, which returns a slice, a pointer or a walk. The same holds for `find`,
      `first`, `last`, `min`, `max`, `min_by` and `max_by`, which return an entry, and not for a consumer that returns
      no part of the walk. A pipeline pulls what the hand-written loop does: `take(n)` pulls exactly `n` entries and
      never asks for one more, `take_while` pulls one past the last entry it keeps, `find`, `any` and `position` stop at
      the first match and `all` at the first failure, so a counting `map` shows it. Every walk and adapter attaches
      `Item`, the type its `next` yields, R-223, so `std/types`' `Foldable` and `types.fold` name it as `W.Item`. That
      it needs nothing more is the acceptance test of R-053, R-185 and R-194.
- [ ] **R-218** A library, `language/core`, not the language: `|>` is the free operator `(_ |> _)`, a macro written in
      nya, R-192, R-255, and `value |> f(arguments)` expands to `f(value, arguments)`: a pipeline reads left to right
      through functions of any module, `entities |> iter.filter(fn(entity) entity.health > 0) |> iter.count()`. The
      symbol is `language/core`'s alone, R-192, in the `pipe` group, below `annotation` and above the comparisons,
      R-269, so `xs |> iter.count() == 0` compares the count and `if let .some(m) := xs |> iter.first()` matches the
      pipe's result, R-276. Its right operand is a postfix chain whose head is a call or a bare name or path, which the
      macro receives as a tree and the expansion checks, so `a |> f(x)?` is `f(a, x)?` and `a |> f?` is `f(a)?`: a bare
      step is a call with the piped value alone, `content |> text.fields |> iter.count`, never a function value passed
      on, and a step whose head is already a call is never called again, so `a |> f(x)` is never `f(x)(a)`. A step is a
      plain call that go to definition and the debugger see, so its left operand is an argument like any other, copied
      where the parameter takes a value, R-217. So a postfix `!` or `?` after a step unwraps the pipeline's result up to
      it, `rows |> iter.collect(memory)!`, R-036, with no parentheses. A call of an attached function, R-185, is the
      same call where the function's module declares the type. That it needs nothing more is the acceptance test of
      R-192 and R-255.
- [ ] **R-275** `if`, `while`, `for`, `unroll for`, `let ... else`, `and`, `or` and `not` are `language/core` templates,
      R-268, over the core `switch` and `loop`, R-267, never compiler forms: `(if _ {_})`, `(if _ {_} else _)`, whose
      `else _` takes a block or another `if`, R-061, so `else if` is an `if` in the other arm; `if let` and its
      let-chain, `(if let _ := _ and _ {_} else _)`, or `(if _ and _ {_} else _)` where a condition stands before the
      first `let`, one `switch` arm with a guard, R-276, and `while let` and `(while _ and _ {_})`, the same inside a
      `loop`; `(while _ limit _ {_})` and `(while _ {_})`, which hands `limit none` on, R-067, each with a labelled
      form, R-230, `(while _ {_})` being `fn($condition: meta.Code, $body: meta.LoopBody) -> meta.Code`, so its
      condition is lazy and runs on every iteration, unlike `if`'s; `(for _ in _ {_})` and `(for:_ _ in _ {_})` over
      `walk`, R-059, R-230, whose loop gets a fresh label and, for a binding of one name, that name as a second label;
      `(_ and _)` and `(_ or _)`, whose left operand is eager and right lazy, so the right runs only when needed, R-101;
      `(not _)`, R-101; and `(let _ := _ else {_})`, one `switch` whose other arm ends the path, R-212. A guard that
      only leaves is written short, `if count == 0: return .error(.empty);`, by `(if _: _)`, `(if let _ := _: _)` and,
      with conditions joined by `and`, `(if _ and _: _)` and `(if let _ := _ and _: _)`: the `switch` of the `if` with
      braces, its body the one statement behind the `:`, R-270, which alone sees the names a pattern binds. It is no
      second way to write any other `if`: `nya format` and `nya fix` leave `if c { return x; }` as written, and no other
      form of `language/core` has a short one. A `for` over a value known at compile time stays a run time loop.
      `(unroll for _ in _ {_})`, with its labelled form, R-230, is a macro that unrolls a walk known at compile time
      into one copy of the body per element, each type-checked for its own element, so a walk over `meta.fields(T)` may
      meet a new type each time, R-075. Each copy is a core labelled block, R-284: `continue` leaves the copy and
      `break` leaves them all. The macro walks with `loop`, never with `for`, ends the walk after its last entry as
      `for` does, R-194, and no macro is overloaded, R-255. These use only `switch` and `loop`, and `for` one `defer`,
      which ends its walk, R-194; the rest of the prelude uses them freely, and a definition whose expansion needs
      itself is a cycle error, R-198.

## Expressions and literals

### Literals

A literal takes its type from where it stands: a number from its parameter or declaration, `.{ ... }` and `.name` from
the expected type, which builds it through its literal hook. Where no type is expected, `T.{ ... }` names one, as C's
`(T){ ... }`. Positional literals are only for sequences. A compile
time literal hands its raw text to a library function or macro, which finds its own holes.

```nya
let velocity := f32x3.{ 3, 4, 0 };
let mut player := Entity.{ transform = .{ position = .{ 0, 1, 0 } }, health = HEALTH_MAX, name = "player" };
let grunt := spawn(.{});
let heading: Direction = .north;
let weight := Velocity.{ 1, 1, 1 }.weight();
const SQUARE_CONFIG := serde.nc_parse(SquareConfig, file.embed("square.nc"), meta.arena())!;
let query := sql"select t.id, g.name from todos t left join tags g on g.todo_id = t.id where t.id > {after}";
```

- [ ] **R-261** Integer, float and character literals are untyped, and so is a `const` declared with `:=` from an
      expression whose operands are all untyped, `const QUEUE_COUNT_MAX := 64;`. An operator over untyped operands only
      folds at compile time on exact integers or exact rationals, never through an overload, and the result stays
      untyped. Folding covers `+ - * / %`, the comparisons, giving an untyped boolean, `<< >>` with a non-negative
      integer amount, `& | ^ ~` over integers as infinite two's complement, so `~0` is `-1`, and `>>` shifts that same
      representation, so it floors: `-7 >> 1` is `-4`, and `and`, `or`, `not` over untyped booleans. `%` with a float
      operand and a division by zero are compile errors at the operator. `/` over two untyped integers divides as
      integers truncating toward zero and `%` is the truncating remainder, as Go's constants do, while `/` with an
      untyped float operand is exact: `const X := 7 / 2;` is `3`, `-7 / 2` is `-3` and `7 / 2.0` is `3.5`. An operator
      that does not fold, a library's `~=`, takes the one overload of its symbol that fits its untyped operands, so `0.1
      + 0.2 ~= 0.3` is `f32` where only `f32` attaches `~=`. Calls and operators default alike: where several candidates
      fit and only untyped arguments tell them apart, those take their defaults below once, over the whole expression,
      and the filter runs again, R-282, so `math.sqrt(2.0)` over `f32` and `f64` overloads is the `f64` one. A literal
      as a receiver has its default type, since its type finds the function, R-185. An untyped value takes the type its
      place expects, R-120, the other operand's type in an operator, R-192, or its parameter's in the one overload that
      fits, R-186. It takes a distinct type wherever it would take the base, in any module, R-033, R-044, so
      `Money(Euro).(250) * 2` is a `Money(Euro)`, and the distinct type's `requires` clause is checked on it while
      compiling, so `let t: Celsius = 200;` is a compile error where `Celsius` requires `value <= 60`, R-154. A `$T`
      binds in R-084's order, an untyped literal given for it last and its default only after that, so `lanes[..] |>
      iter.fold(u32.(0), fn(total, lane) total + lane)` folds in `u32`, and with a bare `0` the accumulator is `s32`. In
      a generic body a literal takes a `T` only through `IntegerLiteral` or `FloatLiteral`, R-310. A literal its type
      cannot hold exactly is a compile error, except a decimal float into a binary float type, which rounds, R-262, and
      an integral float literal takes an integer type when it is exact, `const NS: u64 = 1e9;`. Where nothing gives a
      type, an integer is `s32`, a float is `f64` and a character `char`, R-100, so `let offset := -1;` is an `s32`. The
      variable of a `for` over a range of untyped integers takes the type of its first use in the body, in source order,
      whose place expects an integer type, an index, an argument, an operand or an assignment, so in `for i in 0 .. 4 {
      sum += values[i]; }` it is a `u64`, and `s32` where no use states one, `for _ in 0 .. 4`. A bound that type cannot
      hold is an error at the bound, and where a later use wants another integer type, the error's help types the range,
      `for value in u32.(0) .. 100`, `certain` where that edit leaves no new error and `suggested` where it would, since
      the type cannot take the earlier use's or hold a bound, `u8.(0) .. 300`, R-141. A count or an index states its
      type where it is declared, `let count: u64 = 0;`, or takes it from its place, and a `let mut` initialized only
      from untyped literals must state it, but for a bare `true` or `false`, R-210. An untyped float is an exact
      rational or negative zero, and a fold with a float operand whose exact result is zero takes the sign IEEE 754
      gives it rounding to nearest: prefix `-` flips it, so `-0.0` is negative zero and `-(-0.0)` is `0.0`; a product or
      quotient is negative zero when exactly one operand is negative, `0.0 * -2` and `-0.0 * 2` alike; a sum or
      difference only when both terms are negative zero, `-0.0 + -0.0` and `-0.0 - 0.0`, so `-0.0 + 0.0` and `1.0 - 1.0`
      are `0.0`. Negative zero takes a float type as `-0.0` and an integer type as `0`. A comparison folds as IEEE 754
      compares, so `-0.0 == 0.0` is `true` and `-0.0 < 0.0` is `false`. An untyped integer has no sign at zero: `-0` is
      `0`, and `0.0` in a float type.
- [ ] **R-262** A number literal is one token: a digit, then any run of digits, letters and `_`, a `.` when the token
      holds no `.` yet and a digit follows it, or in a `0x` token hexadecimal digits, `_` only between two of them,
      ending in `p` or `P`, and a `+` or `-` right after the exponent letter, `e` in a decimal token and `p` in a
      hexadecimal one, in either case, so `0x1.FFFFFEp127` and `0xA.F_Fp0` are one token and `0xFF.abs()` a member call
      on `0xFF`. It is then one of these forms, and anything else in the token is a compile error naming the first wrong
      byte: an integer, decimal without a leading `0` unless it is `0` itself, `0x` hexadecimal, `0o` octal or `0b`
      binary; a float, decimal with a `.` between digits, an exponent `e`, or both, its whole part without a leading `0`
      as an integer's, `1.5`, `1e9`, `2.5e-3`, or hexadecimal with a binary exponent `p`, which it must have, as C's,
      `0x1.8p3`, `0x1p-126`, `0x1.FFFFFEp127`, so a port keeps C's exact constants, R-190. The prefixes and the exponent
      letters are lowercase: `0XFF`, `0B1`, `0O7` and `1E9` are errors with a fix to `0xFF`, `0b1`, `0o7` and `1e9`,
      while hexadecimal digits take either case. `_` stands only between two digits, `1_000_000`, `0xFF_FF`. `.5`, `5.`,
      `0755` and a suffix such as `12km` or `1.5f32` are errors with a fix, `Kilometers.(12)`, so `0..5` and `x.0` lex
      one way, and after a member `.` only a decimal integer lexes, so `pair.1.2` is two fields. A decimal with a
      leading `0` has a `suggested` fix, R-141, for each reading that is a literal, the decimal without its leading
      zeros and the octal, `10` and `0o10` for `0010`, `89` alone for `0089` and `0.5` alone for `00.5`, and none is
      `certain`, since the author may have meant either. A literal's value is exact: an integer of at most 65,536 bits,
      a float an exact rational whose binary exponent is at most 100,000 in magnitude, a nonzero value's magnitude lying
      within 2^-100000 to 2^100000, as the integer bound counts bits, and folding past either bound, R-261, is a compile
      error naming the operation. Its type comes from its place, R-261, converting through R-310 once per type and
      value. A decimal float rounds to nearest even into a binary float type, `0.1` and `16777217.0` into `f32`
      included, and is an error only when it overflows the type; a hexadecimal float, an integer literal into a float
      type and a float literal into an integer type are exact or a compile error naming the nearest values, so
      `16777217` into `f32` fails and `const NS: u64 = 1e9;` holds. `nya format` writes hex digits uppercase. Other
      spellings, other bases among them, are prefixed literals, R-195, `base36"ZZ"`, and a complex number is written
      with `std/math`'s constant, `3 + 4 * math.i`. Its primary span starts at that first wrong byte, a decimal's
      leading `0` at that `0`; a hex float without its `p`, `0x1.8`, has no wrong byte and stands at the literal's first
      byte, a certain fix inserting `p0` at its end, and a prefix without digits, `0x`, stands there too.
- [x] **R-100** `'c'` is a character constant of one Unicode scalar value or one escape, untyped like an integer
      literal. Its escapes are R-106's and `\x00` to `\x7F`, so `'\u{1F600}'` and `'\x7F'` are characters, and `'ab'` is
      a compile error, never C's `int`. A character literal is an integer literal of its scalar value for typing, R-310,
      with two differences: where nothing gives a type it is a `char`, and into `u8` it must be ASCII. So `'a'` takes
      `u8`, `u32` or `char`, and `let c: u16 = '\u{1F600}';` is a compile error naming the range. `char` meets no
      `IntegerLiteral`, so `let c: char = 65;` is a compile error whose `certain` help writes `'A'`, and a run time
      integer becomes a `char` only through `char.from`, R-108. An operator over untyped operands one of which is a
      character folds them as integers and gives an untyped integer, never a character, so `'a' + 1` is the integer 98
      and `'z' - 'a'` is 25, and only a lone character literal or constant defaults to `char`. A character literal takes
      no float type: `let f: f32 = 'a';` is a compile error whose `certain` help writes `97.0`.
- [ ] **R-115** `true` and `false` are untyped booleans, R-261: they take `b1` or `b8` from their place and are `b8`
      where nothing gives one, in a `let mut` too, R-210, and a `b1` reads as a `b8`, R-239, while a `b8` converts
      implicitly into a `b1`, since it
      keeps every value, R-031, so `flags.visible = is_visible;` holds. `void` is `language/core`'s
      `pub const void := struct {};`,
      the result of every function written without `->`, R-401: any struct without fields has one value, `.{}`, of size
      0, and stands wherever a type does, a field, a tuple part, an array element or a generic argument, so `map.Map(K,
      void)` is a set with no more code, R-226; `(A, void)` is a type of its own, isomorphic to `A`, R-377.

- [ ] **R-102** `.{ ... }` is the one literal for structs, arrays, slices and vectors, and its type comes from where it
      stands: a declared type, a parameter, a return type or a field, whose `(.{ _ })` hook builds it, R-280. In a `.{
      }` whose type builds from named fields, or given to a `$T` parameter, a bare name `x` is the field `x = x`, as in
      a pattern it binds the field `x`, R-212, `.{ width, height }`, and `nya format` writes that short form wherever
      name and field agree. Where no type is expected, a `.{ ... }` is an error whose fix writes `T.{ ... }`, never an
      anonymous struct that converts later, except as the argument of a `$T` parameter, which a function reads through
      reflection, `io.print_fields("label", .{ small, rounded })` and the fields of `log.info("saved", .{ ... })`: there
      it makes an anonymous struct, the same structural type as a `struct { ... }` written in place, R-213, so two such
      literals with the same field names in the same order and of the same types are one type, their fields carrying no
      default, mark, tag or `///` line, and every `log.info("saved", .{ ... })` of one form shares one instance of its
      callee, and it never converts to a nominal type. A positional `.{ 1, 2 }` where no type is expected is an error
      that offers the tuple `(1, 2)`. `.name` is an enum value whose enum comes from where it stands the same way. `T.{
      ... }` is the same literal with `T` as its expected type, as C's `(T){ ... }`, built by `T`'s hook, R-280, under
      the same clause checks, R-240. It is written where no type is expected, a receiver, `Velocity.{ 1, 1, 1
      }.weight()`, an operand, or a generic argument, and at a `let` or a `const`, `let v := Velocity.{ 3, 4, 0 };`, so
      that a search for `Velocity.{` finds each one built there. In `.nl` source `nya format` rewrites `let v: Velocity
      = .{ 3, 4, 0 };` and `let v: Velocity = Velocity.{ 3, 4, 0 };` to that form, except where the type cannot stand
      before the `.{` as written, as `?Velocity`, and a `T.{ ... }` anywhere else that same type is expected to `.{ ...
      }`; an `.nc` file keeps `const v: T = .{ ... };`, R-410; `T.(x)` is the conversion operator of R-044. A `.{ ... }`
      where a distinct type is expected builds through its base's hook and converts as an untyped literal does, R-033,
      R-044, its clause checked while compiling, R-154, when its elements are untyped literals or constants. One that
      names the fields of a `distinct` struct may hold run time values in any scope, since those fields can be written
      in any scope too, its clause checked then as R-240 checks a struct's; one of an array, a slice, a vector or a
      tuple that holds a run time value converts only where R-044 lets a run time value in.
- [ ] **R-118** Positional `.{ a, b }` builds only arrays, slices, vectors and a type whose `(.{ _ })` hook takes a
      list, R-249, R-280. Structs name their fields, a bare name standing for the field of that name, R-102. A struct
      literal may take the fields it does not name from another value of its type, `.{ volume = 0.0, ..options }`:
      `..value` stands once and last, a trailing comma allowed as anywhere, and an item behind it is an error at that
      item. `value` is any expression of exactly the literal's type, never converted, so what a pointer points to is
      written `..(*pointer)`; the literal's type comes from its place or from `T.{ ... }`, never from `value`, R-102.
      The named fields are evaluated as written, then `value`, once, also where every field is named; each field not
      named is copied from it, and no declared default is used. The clause of the struct is checked once, on the
      finished value, R-240. The other items are named fields: a positional one beside `..value` is an error at it, and
      `..` alone, the rest of a pattern, R-212, is an error that says so. An array, a slice, a vector, a matrix, a
      union, a `@c_union`, an optional and an anonymous struct take no `..value`; where the expected type builds from a
      list, `..3` is a range as ever, `.{ ..3, ..count }`, R-278, so the type decides, not the parser. A union value is
      its variant, `.some(3)`, `.circle(.{ radius = 2 })`, or `.none` for a variant without payload, R-211. Written
      through its type, `Shape.circle(.{ radius = 2 })` or `Option(u32).none`, it builds where no type is expected, as
      `T.{ ... }` does, R-102. A variant with a payload is also a function value, `Shape.circle: fn(payload: Circle) ->
      Shape`, so `Json.array <$> items` and `iter.map(Shape.circle)` need no wrapper; a variant without payload stays a
      constant. An attachment named like a variant is an error, as one named like a field is, R-185.
- [ ] **R-049** A struct literal names every field that has no default, unless it ends in `..value`, R-118, which gives
      the rest. Adding a field without a default breaks every literal that builds the struct. The fields of a bound C
      struct have zeros as defaults, R-304.
- [ ] **R-105** `file.embed(path)` returns a file's bytes as a compile time `Slice(*u8)`, the path relative to the
      calling file, and the file becomes an input of that constant. It is `std/file`'s, a bodiless intrinsic, reached
      through `const file := scope "std/file";`, and the one `std/file` function compile time code may reach, R-077. The
      path is confined to the repository the calling file lives in, the project root or that package's directory under
      `vendor/`, after symlinks resolve: an escape through `..` or a symlink, and an embed of a file another package
      owns, are compile errors naming the path, so a dependency cannot bake a secret of the machine into what it builds.
      Each folder of the toolchain's `lib/`, `std` and `engine` among them, embeds only from itself.
- [ ] **R-195** `name"text"` is a compile time literal. Its text is raw, with `\"` the only escape, and the compiler
      passes it whole. A `name"text"` whose `name` has more than one declaration is an error at the literal's name,
      naming every declaration, R-186, R-255. `name` is any compile time function of its `$text` in scope, one the file
      declares or one that a scope it imports declares, R-258, and never the constant that binds a scope, so `const sql
      := scope "std/sql";` and `sql"..."` stand in one file. It is a function that returns the literal's value, a value,
      a type or a function, as `std/re`'s `re"..."`, or a macro taking a `meta.Literal`, R-255, which finds its own
      holes. The literal holds its raw `text`, its `span` and the fields R-249 names, `is_list`, `elements` and
      `fields`. `text.holes(literal.text)` walks its holes, each a `text.Hole`, `.{ offset: u64, text: String }`, the
      byte its `{` stands at and the code between its braces, and `meta.parse_expression(literal, start, end)` parses
      the code between two bytes of the text into a typed tree that keeps its place in the literal. Every `std` literal
      writes a hole `{expr}` and the literal braces `{{` and `}}`, a lone `}` outside a hole being an error at its byte,
      and each hole is bound as a value, never spliced as text, so a hole cannot inject, R-173, R-174: `sql"..."`,
      `html"..."` and `f"..."`, R-281, are such macros. Holes are in v1. An error the function reports points at its
      byte in the literal. The formatter leaves the text as it is, and the language server colours it by the tree-sitter
      grammar the function's module names.
- [ ] **R-280** A `.{ ... }` literal builds through the expected type's `(.{ _ })` hook, and `T.{ ... }` through
      `T`'s, R-102, a macro given the literal as a `meta.Literal`, R-255. The compiler knows the hook and one
      primitive, `meta.storage_literal(T, literal)`, which builds a `T` from named fields, or a `meta.storage` in order
      from a list, and never calls a hook again, so a hook's own expansion does not re-enter it. Only the hook tells an
      element list from a field literal. `Array` fills its storage from a list, and builds `.{}` as its element's
      declared default repeated, R-237, so `items: T[capacity] = .{};` needs no `meta.default`. `Slice` places a
      constant `Array` for a list, `meta.constant`, in read-only data, R-070, and builds its fields otherwise, so `.{}`
      is the empty slice, writing or not. A list holding a run time value where a slice is expected is a compile error
      whose help declares a local array and slices it, `values[..]`, or for one value writes `slice.of_one(&value)`. A
      type without a hook builds from named fields as a struct does, R-049. The prelude's hooks and
      `meta.storage_literal` are what array and slice literals need, so they cost the compiler nothing beyond them.

### Strings and characters

Text is one type, always valid UTF-8, and nothing writes into it by index. Formatting is `f"..."`, a `language/core`
macro whose holes are checked while compiling. Joining allocates, so it is a call, never an operator.

```nya
const WINDOW_TITLE := "nya tour";

const line_count := fn(content: String) -> u32 {
    let mut lines: u32 = 0;
    for character in content {
        if character == '\n' {
            lines += 1;
        }
    }
    return lines;
};

io.println(f"visits: {visits} of {QUEUE_COUNT_MAX:>4}");
let line := text.join(memory, parts);
```

- [x] **R-106** `"..."` is the one string literal, and its type is `String`. The compiler checks its bytes are valid
      UTF-8, stores them read-only in the executable, and puts a zero byte after them, outside the count, so a string
      literal, and only a literal, also takes the type `*u8` where one is expected, as an untyped literal takes its
      place's type, R-261; a `String` value passes through `.bytes().start`. The escapes are `\n`, `\t`, `\0`, `\\`,
      `\"`, `\'`, `\u{...}` and a `\` that ends its line. A literal may span several lines: a line break in it is a `\n`
      of the text, also in a file whose lines end in `\r\n`, and the next line's indentation belongs to the text as
      written. A `\` at the end of a line joins it with the next: the `\`, the line break and the spaces and tabs the
      next line starts with are no part of the text, so a space between two words stands before the `\`. A `\` with only
      spaces or tabs between it and the line's end is an error at the `\`, whose fix deletes them. `f"..."` reads its
      text as this literal does, these two rules among them, and a `"` inside one of its holes belongs to the hole,
      R-281; any other prefixed literal gets it raw, R-195. `nya format` changes nothing between the quotes, R-004, and
      the grammar of R-007 needs no new token.
- [ ] **R-107** `String` is the one text type, a read-only view of bytes that are always valid UTF-8; it holds `start:
      *u8` and `count: meta.Count`, R-012, the byte count. A literal is a `String` in read-only memory. Text is built in
      a `text.Buffer`, which writes a whole `char` at a time, never by index, so the encoding holds, and whose `view()`
      is a `String`: `text.Buffer.create(memory)` makes one and `write(part)` appends a `String` or a `char`. Bytes
      become a `String` only through `text.from_utf8(bytes)`, which validates, returning `Result(String, union {
      invalid_utf8: u64; })`, the payload the first bad byte's offset, or `text.from_utf8_lossy(memory, bytes)`, which
      replaces each invalid sequence with U+FFFD. `language/core` attaches what reads a `String`'s representation,
      `String.bytes`, `line.bytes()`, a `Slice(*u8)`, `view` and `copy`, and `std/text` is free functions, the
      separator's type picking the overload: `text.split`, `text.fields` and `text.lines` are walks, `text.trim` a view,
      and `text.cut` returns `?(String, String)`. `text.fields` splits at runs of ASCII whitespace and never yields an
      empty part, while `text.split` yields the part between every two separators, empty ones included, so
      `text.split("a..b", '.')` yields `a`, an empty part and `b`, as Go's `strings.Fields` and `strings.Split` do.
      `std/text` also gives `text.find(haystack, needle) -> ?u64`, `contains`, `starts_with`, `ends_with`, `strip_prefix
      -> ?String`, `strip_suffix` and `find_with(haystack, needle, .{ ignore_ascii_case, from })`, comparing bytes, so
      none traps off a boundary; each also takes `Slice(*u8)`. `text.c_string(memory, value)` copies a `String` with a
      zero byte after it for C, and `text.from_c(pointer)` validates a zero-terminated `*u8` into a `String` view,
      returning the same `Result` over the bytes before the zero byte. None of these allocate: each item is a `String`
      view into the source's bytes, a pointer and a length, and a walk's state is its position, so `for part in
      text.split(source, '.')` copies nothing. A view lives as long as the source's storage, a literal forever, a
      `text.Buffer` until it grows or is reset, an arena push until the arena resets; nothing checks this at compile
      time, Purpose and principles, and a view read after its storage is gone traps with kind `memory` in the builds
      R-188 instruments. Keeping parts past the source takes `part.copy(memory)`; every call that may grow an arena
      returns `Result(T, arena.OutOfMemory)` and fails as an arena push does, R-188, `copy`, `text.from_utf8_lossy`,
      `text.c_string`, `text.join` and `iter.collect` included, so it reads `part.copy(memory)!`; `text.split(source,
      '.') |> iter.collect(memory)` copies the views, not the bytes. A `String` slices by byte range, `line[2 .. 5]`,
      trapping with kind `bounds` off a character boundary, and has no integer index: `line[2]` is an error whose fix
      writes `line.bytes()[2]`.
- [ ] **R-108** `char` is a Unicode scalar value, `language/core`'s `@opaque` struct of one `u32` field,
      `@niche(0x110000)`, R-330, so `?char` is four bytes and no program writes the field: only a character literal,
      `char.from` and the walks of `language/core` make a `char`. It is `Equatable`, `Hashable` and `Ordered` by its
      value and has no arithmetic: `char.value()` gives the `u32`, `char.from(value: u32) -> ?char` checks a value, and
      `'a' ..= 'z'` builds a `RangeInclusive(char)` through the `(_ ..= _)` `char` attaches; `language/core` declares
      `RangeInclusive`'s `walk` over `Integer` and over `char`, the second stepping by scalar value and skipping U+D800
      to U+DFFF. `char` attaches no `(_ .. _)`, so a run of characters is written with `..=`. A character literal takes
      `char` from the compiler, which writes its scalar value into the field, R-100, R-401.
- [x] **R-109** `for character in line` walks a `String` as `char`s. Its bytes are `line.bytes()`, a `Slice(*u8)` like
      any other slice.
- [x] **R-111** A `switch` over a `String` takes string literal cases and is compiled to a lookup built at compile time.
- [ ] **R-112** There is no concatenation operator, since joining allocates. `text.join(memory, parts) -> Result(String,
      arena.OutOfMemory)` joins into an arena, failing as a push does, R-107, R-188.
- [ ] **R-209** Formatting is one form, `f"..."`, R-281: a function that prints or logs takes a `String`,
      `io.println(f"clicks: {clicks} of {total:>4}")`, and there is no format string followed by arguments. A hole's
      options are `[[fill]align][width][.precision][type]`, align `<`, `>` or `^`, type `x` or `?`, the debug form, so
      `{x:.2}`, `{x:>8}` and `{x:0>8x}` stand; a width and a precision may be a hole, `{x:0>{width}}` and
      `{ratio:.{digits}}`, each of any unsigned integer type; a hole may hold an `if` expression. An option that does
      not fit its value's type is an error at its byte, R-245. The format options are a library, part of `std/text`, not
      the language. `io.println`, `io.print`, the same without the newline, and `io.print_fields` are macros, as
      `std/log`'s calls are, R-265: given an `f"..."` they write its holes into the stream's buffer, allocating nothing,
      and given any other `String` they print it; only a `String` wanted elsewhere lands in `context.temporary`, R-281,
      so a string kept past the frame or request is copied, `log.push(f"...".copy(allocator)!)`, and `arena.print` is
      the one call that formats into memory the caller names. `io.print_fields(label, .{ ... })` prints one logfmt line,
      R-102: the label, quoted where it holds an unprintable character, then ` key=value` per field in written order,
      each value in its form with no options, a `String` quoted with R-106's escapes only when it holds a space, `=`,
      `"` or an unprintable character, and any other value quoted only for such a character, so that nothing ends the
      line early, steers the terminal or reads otherwise than it is, the unprintable characters being the control
      characters, U+0000 to U+001F and U+007F to U+009F, the line and paragraph separators U+2028 and U+2029, and the
      direction marks U+061C, U+200E, U+200F, U+202A to U+202E and U+2066 to U+2069, so `io.print_fields("label", .{
      small, rounded })` prints `label small=1 rounded=true`. Any value prints through reflection: `{x}` uses the
      attached `format` where there is one, `{x:?}` always reflection, and a value tagged `#secret` prints `<redacted>`
      before either, R-208; a type changes how it prints with one attached function, the shape `Formattable`'s `format:
      fn(value: *Self, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error)`, R-237, whose failure
      is the writer's. A `format` writes its parts with `io.Writer.write(writer: *mut Self, part: String) ->
      Result(void, error.Error)`, overloaded for a `char` and a `Slice(*u8)` as `text.Buffer.write` takes a `String` or
      a `char`, so it calls `out.write(...)!` for each part. A variadic parameter, `..$Values`, keeps its values' own
      types as a compile time tuple that `unroll for` walks, R-275, and passes on whole as `..values`. That the library
      needs nothing more is the acceptance test of R-072 and R-245. With no options a hole prints an integer in decimal,
      a float as the shortest decimal that reads back to the same bits, always positional and never with an exponent,
      with `.0` when integral, so `1e300` prints its 301 digits and `.0` and `1e-300` its leading zeros, `-0.0` with its
      sign, and `inf`, `-inf` and `nan`, a `b8` or `b1` as `true` or `false`, a `char` as itself and a `String` as its
      bytes. Type `x` writes an integer in hexadecimal with no prefix and lowercase digits, as Rust's `std::fmt`, whose
      option grammar this is, writes them, so `{x:0>8x}` pads the digits alone and `f"{m:x}"` with `m = 255` prints
      `ff`. The fill is a space unless given; a number with no align is right-aligned and every other value
      left-aligned; `^` puts the smaller half of the padding on the left, so `f"[{n:>4}]"` with `n = 7` prints `[ 7]`
      and `f"[{s:^6}]"` with `s = "rat"` prints `[ rat ]`. `.precision` rounds the value's exact binary value to that
      many digits after the point, a tie to even, as a decimal float rounds into a binary type, R-262, and
      `convert.round_nearest` rounds, R-031. `{x:?}` quotes a `String` and a `char` with R-106's escapes, writes an enum
      value as `.name` and a struct as `Type.{ field = value, ... }`, `Type` the declared name with its arguments in
      source syntax and no scope, `Box.{ side = 3 }` and `Bag(u32).{ only = 5 }`, a distinct struct as a struct under
      its own name, `Enemy.{ health = 3 }`, and any other distinct value as its conversion, `Money.(7)`, R-033, where
      `{x}` prints a distinct value as its base does; `{x}` of an enum value with no attached `format` writes `.name`
      too, so it reads back as the literal; every other value, a part of a struct included, prints in the debug form as
      a hole with no options prints it, so a `b8` field reads `true`. `std/text`'s golden tests hold every form.
- [ ] **R-281** Any identifier touching `"` is one prefixed literal token, handed raw to the macro of that name, as
      `f"..."`, `sql"..."` and `html"..."`. `f"..."` is a compile time literal from `language/core`, a macro over
      `meta.Literal`, R-195, R-255: it finds its own holes, `{expression}` with options after `:`, and `{{` and `}}` for
      the braces, a lone `}` outside a hole being an error at its byte; a hole ends at the `}` that balances its `{`, so
      a `.{ ... }`, a block or a string literal inside it is ordinary code: in `f"{names["a"]}"` the quotes in the hole
      do not end the text, since the hole is lexed as code, a nested `f"..."` among it; each hole is a typed tree bound
      as a value, never spliced as text, and an option that does not fit its value fails at its byte. A hole is ordinary
      code, so a `$name` in a `quote` splices into it, R-255. A hole whose value is untyped takes the defaults of R-261,
      so `{2 + 3}` prints an `s32`. Its value is a `String` built in an `io.Writer`, R-209, over `context.temporary`,
      R-200, except where a printing call takes it straight, R-209. It is in v1, the prelude's one formatter, and
      `io.println` and `io.print` take a `String` or an `f"..."`, R-209, so `f` is the one way to format.
      `meta.Code.prefixed: fn(code: meta.Code, name: String) -> ?meta.Literal` in `std/meta` is how a macro tells the
      two apart, and any library's macro may ask it: the literal whose prefix is written `name`, its `text` raw between
      the quotes, and `.none` for any other code, a value that such a literal made earlier included.

### Pointers, null and zero

A pointer is never null, and absence is always the written `.none`. Zero is a value of its type, never a hidden absence,
except for a pointer, whose zero is the null address, R-266. So `?*T` costs nothing over `*T`, and every other optional
carries a tag.

```nya
@c_import(.{ library = "c" })
const getenv: fn(name: *u8) -> ?*u8;

const NodeWalk := struct {
    pending: (?*TreeNode)[TREE_DEPTH_MAX] = .{};
    count: u64 = 0;
};

let target := &mut player.health;
*target += 5;
let bound: ?u32 = 3;
let name: ?String = .none;
```

- [x] **R-113** `&name` takes a read-only pointer `*T` to a local, a field or an indexed element, and `&mut name` the
      writable `*mut T`, allowed only when the local is `let mut` or the field or element is reached through something
      `mut`, R-047. `&CONSTANT` takes a `*T` into read-only memory. `.` reads a field through one pointer level, prefix
      `*pointer` reads or writes the whole pointee, `*total += 1;`, a `*T` read where a `T` is wanted reads the value,
      R-283, and an expression dereferences at most one level. An index is a place like a field, R-278, so `&x[i]` and
      `&mut x[i]` give the element's pointer. A pointer is never null, R-254.
- [ ] **R-254** A pointer is never null. A pointer that may be absent is `?*T`, an `Option` of a pointer laid out as one
      pointer with zero for `.none`, so `?*T` costs nothing over `*T` and a C pointer that may be null binds as one,
      R-057. It is read by pattern or `?` like any optional, so a missing pointer is a case the code names, never a null
      it forgot. Converting an integer to a pointer goes through `std/mmio` or a `@c_import`, R-077. Only `?*T` and
      `?c_fn(...)` keep `.none` in the null address; every other optional, `?fn(...)` among them, carries a tag, by
      R-117's table of zeros, except a type with a declared `@niche`, R-330. On `none` too, where address zero may be
      real memory, zero stays `.none`, so a `?*T` never points there and address zero is reached only through
      `std/mmio`, R-181.
- [ ] **R-117** Every variable is initialized where it is declared. `.{}` is the expected type's declared default,
      R-237: a struct's only when every field has a written default, whatever its fields' types, an array's element
      default repeated, R-280, and a slice's empty slice; except where a `?T` is expected: there it builds `.some` of
      `T`'s default, never `.none`, R-120. `meta.zero(T)` is `T`'s zero value, all its bytes zero, and the one way to
      fill memory with zeros. Zero is a value, never absence: a scalar is `0`, `false` or `+0.0`, a vector or matrix `0`
      in every lane, a `char` U+0000, `void` `.{}`, an open enum `0`, a closed enum the value it names `0`, and a
      `flags(E)` the empty set. An array, tuple or struct is each part's zero, its field defaults ignored; `.{}` is the
      defaults. A slice, `Slice(*T)` or `Slice(*mut T)`, holds a bare pointer, so `meta.zero` refuses it under the rule
      below; the empty slice is its default `.{}`, its count `0` and its start `meta.dangling`, R-277, and
      `meta.default` of a slice or a `String` is empty. A pointer is the one place zero means absence, since its zero is
      the null address, R-254, R-266: `meta.zero(?*T)` and `meta.zero(?c_fn(...))` are `.none`, and `meta.zero` of a
      type holding a bare `*T` is a compile error. A zero is never the `.none` of any other optional, R-120. Every other
      union has no zero, `?T` over a non-pointer and `Result` included, because absence is always written `.none`,
      R-120, so `meta.zero` refuses it, and no zero bytes become a silent success or a `some`. No zero exists either for
      a distinct type whose predicate rejects zero, R-154, for a `@link_sized` one, R-041, for a closed enum naming no
      `0`, or for a type whose declared `@niche` is its zero bytes, `Handle(T)` among them, R-187, R-330, since a niche
      is no value of its type. Where a value must be made without an initializer, in a container's unused slots, a field
      default or a generic fill, `meta.default(T)` gives `T`'s declared default, its `Defaultable` membership, R-237:
      `.{}` over its field defaults when every field has one, an array's element default repeated, a tuple's part by
      part, and `.none` for any `?T`; only for a type with no declared default its zero, R-266. A type with neither is a
      compile error at the instantiation naming the type and the use. So `Stack(T, N)` fills its slots with `T`'s
      default: `Stack(String, 8)` builds with empty strings, `Stack(SpawnOptions, 8)` with default options, `Stack(?u32,
      8)` with `.none`, and `Stack(*Entity, 8)` fails naming `*Entity`.
- [ ] **R-120** A union is built only by R-118, with one exception a library chooses: a variant marked `@implicit` is
      built from its payload wherever the union is expected and a payload is given. A union may mark any number of
      variants: a value whose type is one payload exactly takes that variant, and one that converts, R-279, into two
      payloads, none of them exactly its type, is an error at that use naming both, never at the declaration, R-186. A
      payload the value converts into ambiguously makes the wrap ambiguous, reported naming the inner pair, never as a
      mismatch: `u8` into `Outer := union { @implicit inner: Wide; }` is ambiguous where `Wide` marks a `u16` and a
      `u32`. A value that converts into the expected type two ways with different values is the same error naming both:
      `?u8` into `??u32` part by part keeps `.none` the outer one, and wrapped into `.some` makes it `.some(.none)`.
      `Result` marks `value`, so `return x;` in a function returning `Result(T, E)` returns `.value(x)`, a returned
      `Result(T, E)` passes through unchanged, and reaching the end of a `Result(void, E)` function returns success.
      `Option` marks `some`, so `let bound: ?u32 = 3;` and a `u32` passed for a `?u32` parameter build `.some(3)`. The
      wrap sites, where every conversion of R-279 applies, are a `return`, an argument, an operator's operand among
      them, an initializer, the right side of an assignment and a field of a `.{ }` literal, and the expected type
      reaches the arms of an `if` or `switch` that stands in one of them; where none is given, an arm needing one, a
      bare `.none`, takes `?T` from the other arms' `T`. Under an expected type with an `@implicit` variant, a call
      whose result is a bare generic parameter binds it from the expected type, and when the call does not fit that,
      from the variant's payload, then wraps: `return -2;` in a `-> ?s64` function is `.some(-2)`. A `$T` binds by
      equality against the whole parameter type first, except that a bare `$T` given a `*U` or `*mut U` binds `T = U`
      and reads, R-283; only where that fails, through `types.subtype`, so `*$T` binds a `*mut u32` as `T = u32`, R-283,
      and then against the implicit variant's payload, outer first, two implicit variants of one union binding it being
      an error naming both; never through `types.converts`, which is checked once `$T` is bound: `fn(x: ?$T)` given a
      `?u32` binds `T = u32` and passes it through, given a `u32` binds `T = u32` and wraps, and `fn(a: $T, b: $T)`
      called by name with a `u8` and a `u32` is an error. A mismatch with a variable an earlier argument bound names
      that binding: "`A` is `u32` from `value`, so `transform` must take a `u32`". A parameter type `$M($A)` binds a
      type constructor from an instance, read off `meta.generic`, never searched: given an `Option(u32)` it binds `M =
      Option` and `A = u32`; given an instance with more arguments, `Result(u32, Error)`, the first parameter of kind
      `type` binds `A`, so `Array(u32, 4)` binds `A = u32`, and `M` is the constructor with the rest fixed, the section
      `Result(_, Error)`, R-374; `$M($A, $B)` binds the first two parameters of kind `type`, in order, and `M` fixes the
      rest; an argument that is no instance of a generic, or has fewer type parameters, fails to bind, an error naming
      it, and an argument written out, `$M(u32)`, must be equal. A bound `M` applies as any type constructor, `M(B)`,
      and reads what is attached to its constructor, `M.pure`, R-373. An operator joins its two operand types by
      widening first, R-031, R-282, so `(_ + _)` over `$T` given a `u8` and a `u32` binds `T = u32`. The wrap chains
      through nested implicit variants, outer first, until the given type is the payload, so `return x;` in a
      `Result(?T, E)` function returns `.value(.some(x))`, and a value already of the expected type passes through; it
      is the one chain, and a declared conversion never chains, R-279. `language/core`'s `OneOf(A, B, ...)` builds a
      union from types alone, every variant implicit and named by its type's written name, the last segment of a path,
      `Point` for `shapes.Point`, so `OneOf(String, s64)` has `.String` and `.s64`; it is an anonymous union, structural
      under R-253, nested ones flattened and repeats and order ignored, so `OneOf(s64, OneOf(String, s64))` is
      `OneOf(String, s64)`: a union, not a coproduct, whose two `s64` would stay apart in `types.Either`, R-377. A
      payload type with no plain name, `?u32` or `Slice(*u8)`, takes one in a named form, `OneOf(.{ bytes = Slice(*u8),
      count = u64 })`, and two payloads sharing a name, `shapes.Point` and `graph.Point`, two payloads one of which
      converts into the other, and a `$T` inside a `OneOf(...)` parameter are errors at the `OneOf`. A `OneOf` is
      narrowed by patterns; there is no asserting `as`. An inferred literal, `.name` or `.{ ... }`, resolves against the
      union's own variants first and against the payload's type only when the union has no such variant, so `.none` is
      always the optional's. Nothing builds `.none` but `.none`: there is no `null`, no optional field defaults to it
      without `= .none`, and no wrap or conversion yields it; `meta.zero` yields it only for `?*T` and `?c_fn(...)`,
      whose `.none` is the null address, R-117, R-266, and `meta.default(?T)` is it, the declared default of every
      optional, R-237. An error is always built by name, `.error(...)`. A library check, R-246, has `nya fix` rewrite
      `return .value(x);` to `return x;` and `.some(x)` to `x` where the wrap applies.

### Assertions and traps

One statement checks a condition at run time and at compile time alike. Every trap has a kind and ends in one handler.

```nya
assert visits == 3;
assert FRAME_BUDGET_MS > 0;

// Every crash ends in the one `@crash_handler`, plain nya. `std`'s prints the report on the terminal; a program, or an
// engine it imports, puts its own in its place by marking one, as here. Before it runs, in every build, the trap's
// kind, place and message are on standard error and the report, every thread's registers and stack, is in a file. A
// trap a check caught leaves memory sound, so the handler may allocate and format; after a stack overflow, a fault or
// `out_of_memory` it may not. A trap inside the handler prints and exits.
@crash_handler
const crashed := fn(trap: *meta.Trap) -> noreturn {
    if crash.is_sound(trap) {
        io.eprintln(f"please send {trap.report_path}");
    }
    process.exit(101);
};
```

- [ ] **R-121** `assert condition;` traps when the condition is false, in every build, unless `build.nl` turns the
      executable's or the module's checks off, R-240. `assert` lowers to `meta.check`, as a clause entry does, R-240, so
      a condition reading only constants and compile time parameters is checked while compiling, and one that is false
      fails the build, so there is no separate static assert. `meta.check(condition: b8, kind: meta.TrapKind, message:
      String)` traps with `kind` and `message` when `condition` is false and is otherwise nothing; it is core, R-267, an
      intrinsic with an effect, R-247. A `meta.check` whose condition reads only constants and compile time parameters
      is decided while compiling, a false one failing the build with `message` at its site, the site of an `assert`
      being its statement as written, from `assert` to the end of its condition, R-143, R-272; any other runs at run
      time, and `checks = .off` removes it for the kinds this requirement lists as removable, never by turning it into
      an assumption. Any trap while compile time code runs is a compile error naming the kind and the compile time call
      stack, R-143. Every trap ends in the one function the program marks `@crash_handler`, with a default in `std`.
      `meta.TrapKind`, which the compiler supplies, R-401, is the one list of trap kinds: `assert`, `bounds`,
      `overflow`, `shift`, `division`, `tag`, `alias`, `predicate`, `limit`, `handle`, `hole`, `unreachable`,
      `unimplemented`, R-216, `uninitialized`, R-277, `memory`, an AddressSanitizer or reference mode finding routed
      into the capture, R-188, R-349, `out_of_memory`, `stack`, a guard page hit, and `fault`, a hardware fault or a
      signal from C: segmentation, bus error, illegal instruction, a memory tag mismatch or a Windows access violation,
      R-316. `checks = .off`, R-240, removes `assert`, `predicate` but a distinct type's, R-154, `alias`,
      `uninitialized`, whose loads then `freeze`, R-277, and `limit`; every build keeps `bounds`, `overflow`, `shift`,
      `division`, `tag`, `handle`, `hole`, `unreachable`, `unimplemented`, `memory`, `stack`, `fault` and
      `out_of_memory`. `debug`, `test` and `fuzz` builds ignore `checks = .off`, since there the checks are the oracle,
      and a removed check is never an assumption, no `llvm.assume` and no `unreachable` on its failure path. A check
      lowers to LLVM's `llvm.*.with.overflow` intrinsic or the comparison its kind needs and a branch to a trap call of
      its own, marked `nomerge` so no two sites share one, and the kind and site come from a side table keyed by the
      trap's address, never from call arguments, so the hot path pays one branch. The handler's type is `fn(trap:
      *meta.Trap) -> noreturn`, `meta.Trap` holding `kind`, `site`, the message, the stack of R-242 and `report_path`,
      where the report of R-208 was written before the handler ran. A second handler, or one of another type, is a
      compile error. This mark is the one point where a program puts in its own handler, in any of its files, an engine
      it imports included, and it replaces `std`'s default whole. It never replaces the capture, which has written the
      report by then on preallocated memory and raw system calls, R-208, so no handler can cost a report.
      `crash.is_sound(trap)` is true for a trap a check caught, `memory` included, which leaves memory sound, and false
      for `stack`, `fault` and `out_of_memory`, after which a handler keeps to raw system calls and touches no heap, as
      the default does. The capture also writes the trap's line, always and before any handler runs, so a program with a
      handler of its own prints it too. On a sound trap it first flushes standard output, so what the program printed
      before the trap stands ahead of it, in order; on an unsound one, `stack`, `fault` or `out_of_memory`, it drops the
      buffer and touches no heap. Then it writes to standard error, after any log lines there, R-265, first the line
      `trap: <kind> at path:line:column`, the path as the file's diagnostics name it and the column the byte column,
      R-140, of the trap's site, then the message. `std`'s default handler writes the rest to the terminal alone, since
      `std` opens no window and starts no process for a crash, and ends the process with status 101, which no
      `exit_code` of R-242 uses, so a test and a differential tell a trap from an error return; the lines after the
      first, R-164's and R-242's, are not fixed: the stack, the locals where R-164 prints them, and the report's path.
      `nya crash` renders the report whole. A trap's site is the operation as written in the innermost frame outside
      `std`, as `meta.caller()` gives it, R-063, R-143: an operator's first byte, a compound assignment's `+=` and an
      index's `[` included; a call's first byte, its callee path's, for the call's own checks, `alias` among them,
      R-087, R-192, and for a check inside a `std` function it reached, so `math.div_truncate(a, b)` names its `math`; a
      template's form as written, the `assert` or `while`, for a check the template makes, R-272, R-273, so a failed
      `assert` names its `assert` keyword and a walk's check its `for`; the call that left the argument out, for a check
      of a parameter's default itself, R-063, a function that the default calls being a frame of its own. A conversion
      `T.(x)` is the operator `T.(_)`, R-044, its site the `.` that opens its `.(`, so the two checks of
      `u8.(Score.(raw))` stand apart; a `limit` trap's site is the operation that passed the bound, R-067: the recursive
      call for `depth`, the call for `calls`, and the `while` or `loop` word for `iterations`, the line naming the
      entry's kind. A failed `requires` entry's site is where the check runs and the fault lies, R-240, R-319: the call
      for an input entry, the `return` statement for an entry naming the return, the writing statement or the outermost
      bare block for a struct, distinct struct or variable clause, the literal for a build, the conversion into a
      distinct type and the store for a `*mut` store. `meta.Trap.site` holds that site, and R-242's stack still shows
      the `std` frames, each marked inlined where it was. A trap inside the handler prints the report and exits with
      status 70, without running it again. A trap never unwinds, through nya or C frames: a trap inside a C callback
      symbolizes the C frames in its stack and ends the process, and the one place a sound trap does not end the process
      is a `testing.boundary` in a `test` or `fuzz` build, R-334.
- [ ] **R-325** A program's illegal behaviour is this closed list, each with what detects it: an access through a
      pointer whose target's lifetime ended, or outside the provenance it was derived from, R-327, found by
      AddressSanitizer modes, R-188, and the interpreter's reference mode, R-335; a data race on a non-atomic location,
      R-333, found by R-297 in `test` and `fuzz` and by the reference mode; a value outside its type's valid bit
      patterns, R-329, found by the `tag` check at its first read and by the reference mode at every typed load; a
      `c_fn` or `@c_import` call whose signature does not match the C function, and an `asm` block or `std/mmio` access
      breaking what it declares, R-241, R-181, found by nothing and listed so no one assumes a check. Everything else a
      nya program does has one meaning, a value or a trap kind of R-121, and every other unspecified result names the
      set it is drawn from: NaN bits, R-042, padding, R-330, the order of two provenances, R-327, and `meta.storage`
      read with checks off, R-277. The backend emits only the LLVM attributes and metadata whose violation is on this
      list, `nonnull` on `*T`, R-254, alignment and the alias scopes of R-087, and a test of the compiler's suite scans
      emitted modules for any other that adds undefinedness: `noundef` on loads, `range`, `inbounds` on `meta.element`,
      `!nonnull` on loads from C memory.
- [ ] **R-316** A library, `std/thread` with `std/crash`, not the language: every thread nya starts gets a guard page
      below its stack and an alternate signal stack, so a guard page hit reaches the capture of R-208 as a `stack`
      trap, and a foreign thread gets both when its context is first built, R-227, and the main thread gets both before
      `main` runs. Windows uses a vectored exception handler and `SetThreadStackGuarantee`. On Android the handler
      chains to the runtime's through its signal chain, so ART's own null checks and stack overflow handling keep
      working. The recursion bounds of R-054 and the frame sizes give each `thread.start` a stack size by default, so a
      bounded program never hits `stack`. Where the capability table has no guard pages or signals, R-308, a `none`
      program reaches the capture through the exception vectors it declares, R-180, and on `wasm64-web` an engine trap
      ends the call into wasm and the loader writes the report. That it needs nothing more is the acceptance test of
      R-121 and R-235.

### Evaluation order

Everything evaluates left to right as written, so a seed draws in one order on every executor.

```nya
grid[pick()] = roll();                           // grid, then pick(), then roll()
let point := Point.{ y = draw(), x = draw() };  // y draws first: written order
```

- [ ] **R-326** Evaluation is strictly left to right in source order, stated once for the core, R-267: a call evaluates
      its callee, then its arguments in written order, then its defaulted parameters in parameter order, R-063, then its
      entry clauses in written order, R-240, then the body; an operator use is a call, its operands left to right, an
      eager template operand included, R-268, and `|>` evaluates its left side first, since it is the first argument,
      R-218; a place is evaluated before the value stored into it, so `grid[pick()] = roll()` evaluates `grid`, then
      `pick()`, then `roll()`, through `(_[_] = _)` or the writing `(_[_])` alike, R-278, and a compound assignment
      evaluates its place once, before its right side, R-116; a `.{ }` literal evaluates its fields in written order,
      never declaration order; a field left to its default is evaluated after the written fields, in declaration order,
      each default a compile time constant, R-070, so `rotation: f32x4 = .{ 0, 0, 0, 1 }` stands and
      `stamp: u64 = context.clock.now()` is an error naming the field; `and` and `or` evaluate their right operand only
      when needed, R-101; and defers run in reverse, after the return value is built, R-056. So `context.random` draws,
      effects on `context.output` and the first trap a program hits are the same on the interpreter and every backend.

## Methods and overloading

### Attached functions

A type's functions are plain functions attached by name, the receiver written as the first parameter. Any scope may
attach to any type, but only the declaring scope's attachments travel with it, and only they or the shape's own scope's
make it meet a shape. So coherence is local and needs no program-wide check.

```nya
const Entity.is_alive := fn(entity: *Entity) -> b8 {
    return entity.health > 0;
};

const f32x3.length := fn(vector: f32x3) -> f32 {
    return math.sqrt(math.sum(vector * vector));
};

let alive := player.is_alive();
let port := u16.parse(text)!;
```

- [ ] **R-185** A function is attached to a type by its name: `const Entity.damage := fn(entity: *mut Entity, amount:
      u32) { ... };` attaches `damage` to `Entity`, and `entity.damage(10)` calls it, as `Entity.damage(&mut entity,
      10)` does. The receiver is the first parameter, written out like any other, of type `T`, `*T`, `*mut T` or a
      struct of arrays of it, the struct `meta.soa(T)` constructs, to which the function attaches, R-170. A batch form
      over a run of elements attaches to `Slice`, `const Slice.damage := fn(entities: Slice(*mut Entity), amount: u32)`,
      and a call on a `Slice(*Entity)` finds only what is attached to `Slice`, never `Entity`'s own, R-277. An attached
      function whose first parameter is not of the type is an associated function, called through the type:
      `u16.parse(text)`, `Ordered.lexicographic(Point)`, `Result.from_residual(residual)`. Nothing attaches by accident:
      a function whose first parameter happens to be the type stays free, called as a function or through `|>`, R-218.
      Any constant attaches the same way, a value, a type or a table, read through the type: `language/core` attaches
      `zero`, `one`, `minimum`, `maximum` and `bits` to every integer type, `u32.maximum`, and `zero`, `one`, `epsilon`,
      `infinity`, `nan`, `minimum` and `maximum` to every float type; a float type's `minimum` is its most negative
      finite value, `-f32.maximum`, as Rust's `f32::MIN` is, so `minimum` is the least finite value of every numeric
      type and `math.clamp(value, T.minimum ..= T.maximum)` reads alike for both; a program attaches its own, `const
      NodeIndex := distinct u32;` with `const NodeIndex.none := NodeIndex.(u32.maximum);`, read `NodeIndex.none`; a
      compile time table is one, R-083. Any scope may attach to any type, a built-in or another library's included,
      `const s32.color := fn(value: s32) -> Color { ... };`, by the visibility rule of R-222, under which a foreign
      attachment serves calls and never a shape. A type built by a type constructor takes the constructor scope's
      attachments, `const Stack.push`, as its conversions do, R-044. An attached function stays a plain function: no
      hidden receiver, no state, no dispatch. A call on a `*T` receiver takes `&` of its receiver itself. A receiver or
      operand that is no place is materialized in a temporary, a stack local of R-327 that lives to the end of the
      enclosing statement, and one in the value of a `let` whose name a template's quote writes itself, or in an operand
      that value holds, to the end of the block of the quote which that `let` is in, so what a `for` walks lasts as long
      as the `for`, R-275, while one in `let pattern := value else { ... }`, whose names are its user's, ends with that
      statement; `&` written by hand takes only places, R-113. A place with no address, a `b1` field or element, R-239,
      a lane or a matrix column, R-045, or a field of three lanes with another in its tail, R-092, passes to a `*T`
      parameter, receiver or operand as a value does, copied into such a temporary, and to a `*mut T` one is a compile
      error naming the place. One on `*mut T` takes `&mut` only where the receiver is a `mut` local or already a `*mut`,
      so writing stays visible where the value is declared, R-047. A type may not have a field and an attached function
      of the same name. An attached call that finds no attachment, `corner.origin()` on an associated function, which
      the error says is called through the type, or `rat.heal(5)` on a free one, is an error whose primary span is the
      member name after `.`, as an unresolved name's is, R-140; one whose receiver cannot give the pointer its first
      parameter takes, a `*mut T` from an immutable local, a call result or a place with no address, has its primary
      span on the receiver, the value the error names, R-282.
- [ ] **R-222** A `pub` attachment from the scope that declares a type goes wherever the type goes. A non-`pub` one is
      seen only where the declaring scope's non-`pub` names are, R-022, and makes the type meet a shape only there, for
      a clause that stands there and for a call or a type written there. A batch function counts as its element's own:
      one attached to `Slice` whose first parameter is a `Slice` of `E` or of a pointer to `E`, `const Slice.hurt :=
      fn(entities: Slice(*mut Entity))`, R-185, and that stands in the scope that declares `E`, goes wherever `E` goes,
      as `E.poke` does. One from any other scope, a foreign attachment, is seen only in that scope and in the scopes
      that import it directly, an import that counts as used, R-124, never further, so two libraries attaching to one
      type never meet unless one scope imports both, and there a call both answer is an error naming both. The declaring
      scope's attachments and operators always win: another scope attaching a name the type already has is an error at
      the attachment. A foreign attachment serves calls, `velocity.length()`, and never makes a type meet a shape,
      R-223, or an induced one, R-237: membership comes only from attachments in the type's declaring scope or in the
      shape's, `std` for the built-in types. To give a foreign type a membership, a scope wraps it in a `distinct`,
      which inherits the base's attachments, R-033, and attaches there. So membership is the same in every scope outside
      the declaring one, coherence is local, and `Map(Point, u32)` hashes one way in the whole program with no
      program-wide check. Go to definition lands on the attachment, and `nya query symbols '<Type>.*'` lists every
      attachment of a type, each one a symbol, R-340. Replaces the `@extension` mark: attaching is the one form.

### Overloading

Any function but a macro overloads by its parameter types or its return type, and an operator is a function, so it
overloads the same way. A use that does not resolve to exactly one declaration is an error, and an annotation picks.

```nya
const spawn := fn(options: SpawnOptions) -> Entity { ... };
const spawn := fn(name: String) -> Entity {
    return spawn(.{ name });
};

const origin := fn() -> f32x3 {
    return .{ 0, 0, 0 };
};
const origin := fn() -> Transform {
    return .{ position = origin() };
};

let rat := spawn("rat");
let start: Transform = origin();
// let start := origin();   error: two overloads of `origin` fit
```

```nya
// The batch holds the loop. It attaches to `Slice`, so a call on a `Slice(*Entity)` finds only `Slice`'s attachments.
const Slice.damage := fn(entities: Slice(*mut Entity), amount: u32) {
    for entity in entities {
        entity.health = math.subtract_saturate(entity.health, amount);
    }
};

const Entity.damage := fn(entity: *mut Entity, amount: u32) {
    slice.of_one(entity).damage(amount);
};
```

- [ ] **R-186** A name may be declared more than once in one scope, the declarations differing in their parameter types
      or their return type, and operators overload the same way, R-192. Two declarations of one name in one scope that
      differ in neither, or two of one name that are not both functions, are a compile error at the second in stable
      order, naming both. Every use resolves to exactly one declaration
      from its argument types and the type its result must have: a use that fits none or several is a compile error
      naming the candidates, and an annotation picks, `let start: Transform = origin();`. An untyped literal argument
      takes the type of its parameter in the one declaration that fits, and where several fit the one defaulting rule of
      R-261 applies. A name written as a value, `spawn` or `(_ < _)`, resolves from the function type it must have, a
      postponed argument where it is one, R-313. Overloads that differ only in defaulted trailing parameters, R-063, are
      legal and an error only at a call that cannot tell them apart. A value receiver and a batch receiver,
      `entity.damage(10)` and `entities.damage(10)` over `*mut Entity` and `Slice(*mut Entity)` or a struct of arrays,
      are two attachments to two types, never one overload set, the batch attached to `Slice`, R-185, so a call finds
      only the one its receiver's type holds. The batch form is the real loop, and a `std/check` check, R-246, warns
      when a one-value form beside it does not call it. The general rule: whenever a call cannot choose exactly one
      function, it is a compile time error at that use, never at a declaration, so a free and an attached operator over
      one operand tuple are an error only at a use that sees both, R-192. The rule covers overload sets only: a pattern
      shape two imports declare is an error at the import, R-270, a foreign attachment of a name the type has is an
      error at the attachment, R-222, and a symbol in two groups at the second, R-269. A macro and a compile time
      literal function are never overloaded, R-255: a name used as a compile time literal must have one declaration, so
      a literal use `name"..."` of a name with more than one declaration is an error at that use, and the declarations
      stand. Among several declarations a candidate fits a use when every `$`
      binds, R-051, each argument's type is its parameter's exactly, or the argument is an untyped literal its
      parameter's type holds, R-261, and the compile time entries of its `requires` hold for the use, R-082. An entry
      that traps or passes its step budget while the filter evaluates it is a hard error at the use, naming the
      candidate and the entry, never an exclusion, so no error vanishes into "no candidate fits"; a cycle through
      resolution, an entry that needs the call it filters or a constructed scope, R-243, whose members feed the overload
      set its own construction resolves, is an error naming the chain. A candidate whose entries fail is excluded, so
      overloads specialize by shape: `fn(values: Slice(*$T)) requires T: Hashable` beside
      `fn(values: Slice(*$T)) requires T: Ordered`, a type meeting both being the ambiguity error. An inferred
      `.{ ... }` or `.name` excludes every candidate whose parameter type it cannot build, by field names or variant
      name, so `spawn(.{})` and `spawn(.{ name })` take the `SpawnOptions` overload over `String`; it ranks nothing.
      Conversions, R-279, widening, R-031, `*mut T` to `*T`, R-283, an error union's widening, R-253, and the wrap of
      R-120 among them, count for nothing during the choice: they are the second tier of R-282, tried at a node only
      when no candidate fits it exactly, and a name with one declaration converts its arguments the same way. No
      candidate wins by fitting more closely, so a `u8` given by name to overloads over `u32` and `u64` is an error, and
      an annotation picks. Resolution reads the whole expression in two passes, R-282, `entity_place(origin())` taking
      the `Transform` overload. A name written as a value where nothing gives a function type is an error when it names
      several. A name's overloads are one set: `const .{ spawn } := scope "game";` and `meta.declarations(s)` take the
      whole set. Only the declaring scope adds to a set, so binding one name from two scopes is an error naming both. No
      other scope may attach a name the type's declaring scope attaches, with any signature, R-222. A shape's
      requirement is met by the one overload whose type meets it once `Self` is put in, contravariantly in its
      parameters, R-223. A header names every overload, R-256, and defaults stand only on the definition, R-063. Every
      function's stable symbol carries its signature, R-025. Overloading by parameter types lands first and by return
      type in a later phase, P6 under Plan.
- [ ] **R-282** Overload resolution takes two passes over a whole expression, as Ada's does. Bottom up, each
      subexpression collects the set of result types its candidates could give, without duplicates: a sorted list of
      type patterns, which may hold holes a free `$T` leaves for the expected type to fill, as `.none` and
      `from_residual` do, R-051, plus at most one literal class such as "any integer", which is a predicate over types,
      never a list, so every `distinct` over an integer belongs to it unenumerated, R-033; top down, the expected type
      picks one from each set, unifying it with the patterns, and the choice flows back to the leaves. Where the
      expected type is in no member of a set, the set must hold exactly one type, which converts at the wrap site,
      R-120, R-279, or the use is an error naming the set. The work grows with the expression and its candidates, never
      with their combinations, so no step budget bounds it, R-014; function literals and names as values wait outside
      the choice, R-313, and an argument that is a call binding a free variable from its result checks against the
      parameter type once the earlier arguments bound it, so `port <|> Option.pure(80)` over a `?u32` builds a `?u32`,
      never a `?s32`. Widening never chooses between overloads: it joins an operator's two operand types only where each
      is one known type, into the one operand type the other widens to, R-031, R-192, and the candidate over the wider
      type is the one that fits. Two scalar operands, each itself or read through its pointer, of two types of which
      neither widens to the other never widen in the second tier either, so no operator over a third type takes them,
      R-192, a shift's right operand excepted, R-116; an operator over exactly the two types fits before they join. Any
      other operands widen there as arguments do: two `u8` over a free `(_ <+> _)` on two `u32` alone take it. An
      untyped literal has no known type, so an operand beside one converts in the second tier as an argument does,
      though a shift's left operand always keeps its type, R-116. An operand, a receiver or an argument whose set holds
      several types fits only exactly, so `math.sqrt(2.0) * x` with `x: f32` takes the `f32` overload of `sqrt`. With
      nothing expected, mixed widths take the wider operand type. The expected type does not reach through an operator
      to widen its operands: `let t: u64 = a * b` over two `u32` multiplies as `u32`, then the result widens to `u64`,
      and a program that wants the product in `u64` widens an operand first, `let wide: u64 = a;`. The expected type
      comes only from the statement the expression stands in, never from a later use, so no later statement types an
      earlier `let`. Ambiguity counts derivations, not candidates: one candidate reached by two different choices below
      it is an error naming both, as two candidates are, the error naming the candidates of every node where the
      derivations differ. A second tier, the conversions of R-279, `widen` and a scope's own `@implicit` functions, is
      tried at a node only when no candidate fits that node exactly, decided per node, never for the whole expression,
      so a conversion deep in one argument never changes the choice at the root: `f(3)` over `f(?u32)` and `f(u64)`
      takes `u64`, while `f(3)` over `f(?u32)` alone takes `u32` and wraps. Calls and operators default literals alike:
      where the top-down pass leaves several candidates and only untyped arguments tell them apart, those arguments take
      their defaults of R-261 once and the filter runs again, so `math.sqrt(2.0)` alone takes the `f64` overload. Once
      means once over the whole expression: an argument that is itself such a call or operator counts through its own
      arguments, so `math.sqrt(2.0) + math.sqrt(3.0)` defaults both literals together. Where an argument of a known type
      tells candidates apart anywhere among them, none defaults, and a defaulted literal then fits its default type
      exactly or not at all. A reading and a writing overload that differ only in pointer mutability, R-278, resolve to
      the reading one unless the place demands writing or the value is a `*mut` pointer, which the writing one alone
      takes exactly, before any literal defaults; where both give one type no place can demand it, so it is the reading
      one, and of more than two it is the one that reads wherever another writes. A parameter both members of such a
      pair fit, an operator's or a receiver's included, is an error where their results differ, a `u32` parameter
      reading through a `*u32` and a `*mut u32` alike, whose fix is a typed `let`, `let view: Slice(*u32) = values;`, or
      an explicit writing call. Two methods of one name that differ in their receiver's pointer and whose results differ
      in more than a pointer's mutability are no such pair, and the receiver's place picks, R-194, the writing one on a
      `mut` place: so a `for` over a `mut` array takes the writing `walk`. A `*$T` binds a `*mut U` only through
      `types.subtype`, R-120. Where the only fit needs a `*mut` the value cannot give, the error stands at the value and
      names it, "`values` must be `let mut`", or says that its pointer only reads, never the candidates. Where both
      members of a mutability pair fit, the error stands at the argument expression, which a typed `let` replaces; an
      ambiguous derivation stands at the root call, each node where the choices diverge a secondary span. Every node
      that no candidate fits though each of its arguments resolves is an error of its own, R-142, `(p * c) + (c * p)`
      two, and a node over one of them says nothing more.
- [ ] **R-313** A function literal without parameter types, R-219, and a name written as a value, `(_ < _)` or `spawn`,
      R-186, are postponed arguments: they take no part in choosing an overload. The other arguments and the expected
      type must first leave one candidate, or several whose parameter type at that position is the same function type;
      then the literal or name is checked once against that type, with every variable the other arguments bound
      substituted, so a constructor an operand binds gives the literal's arms their union: `port >>- (fn(p) if p < 100 {
      p } else { .none })` checks as `port.bind(...)` does. Otherwise the use is an error naming the candidates and
      asking for the literal's parameter types or an annotation. A literal with every parameter type written takes part
      like any argument, its result type computed once. Nothing refines the choice by a literal's return type. So
      overloads by parameter type and literals typed by their candidate, the two parts of Lippert's encoding of 3-SAT
      into C#'s resolution, never meet, and a nest of literals checks in linear time.
- [ ] **R-279** A function marked `@implicit` is a declared conversion, the second tier of R-282: where no candidate
      fits a node exactly, the overload filter counts an argument of its parameter type as fitting its return type, and
      the node converts through it, at every wrap site of R-120. After the binding pass, an argument whose parameter
      type is a bound `T` is a wrap site, so with `total: u64` and `count: u32`, `total + count` widens `count`. Any
      module may declare one, seen only in its scope and the scopes that import that scope directly, R-124, as a foreign
      attachment is, R-222, so a library's conversions reach no program that does not import it, and a mismatch one
      would fix is an error naming the import to add, R-141. One applies per site, never a chain of declared
      conversions; R-120's wrap chain is the one chain. A conversion applies only where its `requires` holds. The
      prelude's one is `widen`,
      `fn(value: $T, site: meta.Location = meta.caller()) -> $U requires types.converts(T, U)`, returning
      `types.convert(U, value, site)`, which records `site` where it widens a `const`-bound error union, R-213, a copy
      part by part, over two relations `std/types` writes in nya from the compile time queries `meta.kind(T)`, the kind
      as a `meta.Kind`, a union R-401 supplies, `.union` and `.distinct` among its variants, `meta.pointer(T)`,
      `meta.generic(T)`, `meta.part_types(T)`, `meta.argument_types(T)`, `meta.argument_values(T)`,
      `meta.held_by_value(generic, index)`, whether a by-value part holds that argument, `meta.covariant(generic,
      index)`, whether the layout uses it covariantly only, and `meta.represents(U, T)`, whether every value of `T` is
      exactly one of `U`; the relations are never annotated, each a plain function with an equality fast path, then a
      per-thread memo of (from, to) pairs cleared after each call site's resolution, coinductive on a pair reaching a
      recursive named type, under the step budget, R-078, Overload and return-type resolution in `COMPILER_SPEC.md`:
      `types.subtype(T, U)`, the same bits, `*mut T` into `*T`, R-283, `noreturn` into anything, a writing pointer only
      to the same target, and through an instance of one generic in each argument the declaration uses covariantly only:
      held by value, under `*` or in a reading slice, never under `*mut`, in a writing slice, in a function type or in a
      `distinct`; any other argument must be equal, a phantom argument, one no part uses, included, so `Cell(*mut u32)`
      never passes as `Cell(*u32)` for `Cell := struct(T: type) { slot: *mut T; }`, whose callee could store a reading
      pointer where the caller writes. The variance of each parameter is inferred from the layout, never declared, and
      `nya query layout` shows it, R-340; and `types.converts(T, U)`, a copy: `subtype`, widening, R-031,
      `errors_widen`, an error into a union holding all its variants or into `error.Error`, R-253's lattice, a union's
      implicit wrap, R-120, and part by part through by-value arrays, tuples, struct fields and the payloads of two
      instances of one generic union, variant by variant, `?T` and `Result(T, E)` among them, so `Result(u32,
      arena.OutOfMemory)` converts into `Result(u32, union { full; out_of_memory; })`, R-035, and `let cells: Cell[2] =
      names;` converts a `String[2]`. Two anonymous structs, R-213, convert field by field as two tuples convert part by
      part: both have the same field names in the same order, as two tuples have the same number of parts, and each
      field's type converts into the other's, so `struct { width: u32; }` converts into `struct { width: u64; }`,
      whatever defaults, marks, tags or `///` lines the fields carry, since the copy takes values. One field that does
      not convert, another name or another order refuses the whole struct, and an anonymous struct and one that is not,
      `const`-bound or built by a function body, R-071, never convert into each other. Two instances of one generic
      convert part by part only: an argument no by-value part holds, a phantom, R-048, or one reached only through a
      pointer or handle, must be equal, so `Handle(Player)` never becomes `Handle(?Player)`, and a `@synchronizes` type,
      R-250, never converts. A pointer or slice to another layout never converts, the error offering `slice.map` or
      `iter.map` with an arena, and a writing slice never converts to another element type. Function types relate only
      by equality, struct types have no width subtyping, and distinct and predicated types stay out of both relations,
      `T.(_)` being their conversion, R-044. Where `subtype` holds, `widen` is a cast and emits no code, and the
      language server marks every other conversion it applies, as it marks an allocation, R-193. A `std/check` lint,
      R-246, flags an `@implicit` other than `widen` whose body allocates or loops, a warning, R-144, since the call
      site shows no cost, and a fuzzed law checks every pair `std` declares: `widen(widen(x)) == widen(x)`, and
      `subtype` agrees with `converts`.

## Operators

### Operator functions

An operator is a function named by the expression it builds, so code parses without reading a library and go to
definition lands on a plain function. One whose first operand is not the type it serves is free. Indexing, ranges and
control flow are operators too: a name may be mixfix, with words and block operands, so `if`, `while` and `for` are
`language/core` templates over the compiler's one branch and one loop.

```nya
const Price.(_ + _) := fn(left: Price, right: Price) -> Price {
    return .{ cents = left.cents + right.cents };
};

const Price.(_ * _) := fn(price: Price, count: s64) -> Price {
    return .{ cents = price.cents * count };
};

const (_ * _) := fn(count: s64, price: Price) -> Price {
    return price * count;
};

const (_ in _) := fn(value: $T, span: *Span(T)) -> b8
requires T: Ordered
{
    return value >= span.start and value < span.end;
};

total += 3 * price;
slice.sort_by(releases[..], (_ < _));
```

```nya
const Board.(_[_]) := fn(board: *Board, cell: Cell) -> Tile {
    return board.tiles[cell.row][cell.column];
};

const Board.(_[_] = _) := fn(board: *mut Board, cell: Cell, tile: Tile) {
    board.tiles[cell.row][cell.column] = tile;
};

board[.{ row = 1, column = 2 }] = .wall;
```

```nya
// Trimmed from `language/core`. `{_}` is a block operand; `meta.Code` is lazy, spliced where the template places it.
// `else _` takes a block or another `if`, so `else if` chains and `else 2` fails the build.
pub const (if _ {_} else _) := fn(condition: b8, $then: meta.Code, $otherwise: meta.Code) -> meta.Code
requires (otherwise.kind == .block or otherwise.word == "if")
{
    return quote { switch $condition { case true: $then; case false: $otherwise; } };
};

// The right side is lazy, so it runs only when the left is true.
@precedence(.and)
pub const (_ and _) := fn(left: b8, $right: meta.Code) -> meta.Code {
    return quote { switch $left { case true: $right; case false: false; } };
};
```

- [ ] **R-192** An operator is a function named by its symbol, as in Haskell, attached like any other, R-185, or free:
      `const Price.(_ + _) := fn(left: Price, right: Price) -> Price { ... };`. Underscores in the name mark every
      operand, always, so a name reads as the expression it builds and parses without knowing the symbol: `(-_)` is
      prefix, `(_!)` postfix, `(_ in _)` tests membership, `(_[_])` indexes, `(_[_] = _)` writes, `(_ .. _)` builds a
      range and `(for _ in _ {_})` is `for` itself, R-275. A name may be composite and mixfix, with words, `{_}` block
      operands and pattern operands, R-268, matched by R-270. A name of words opens at a leading word and takes operands
      and words by turns, `(shout _)` or `(raise _ by _)`, as a form does, R-270. A name no use reaches is an error at
      its declaration that names the forms that work: `(_ plus _)` has no leading word, and in `(plus _ _)` a second
      operand follows the first, so a scope writes `(plus _ to _)` or names a symbol, `(_ <+> _)`; `(_ in _)` alone is a
      word between its operands. `T.(x)` calls the operator `T.(_)`, R-044. Written alone the name is that function as a
      value, `slice.sort_by(releases[..], (_ < _))`, and called by name it takes its operands in order, `(_ + _)(a, b)`.
      Each operand of an operator use passes as a receiver does, R-185: to a `*T` parameter as `&`, to a `*mut T`
      parameter as `&mut` only from a `mut` place, otherwise by value, so `value > best` and `5 in span` need no `&`; a
      call's arguments never get an automatic `&`, `left.major.compare(&right.major)`. The parameters follow operand
      order, never receiver first. By convention, unchecked, an operator attached to a type takes that type as its first
      operand, `Price.(_ * _)` over `fn(price: Price, count: s64)`. One whose first operand is another type is free,
      attached to no type, `const (_ * _) := fn(count: s64, price: Price) -> Price`, and may be generic in that operand,
      `const (_ in _) := fn(value: $T, span: *Span(T)) -> b8` with `requires T: Ordered`. Each requires what its test
      uses, so `std`'s `in` over a slice requires only `Equatable`. A free operator, a template of R-268 from P1b among
      them, is seen like a foreign attachment, R-222, in its scope and the scopes that import it directly, an import
      that counts as used, R-124; it serves calls and never makes a type meet a shape. `(for _ in _ {_})` is not `(_ in
      _)`: its first `_` is the loop's binding, a pattern operand. Operators overload like any function, R-186, and an
      untyped literal operand takes the type of its parameter in the one overload that fits, so `3 * price` resolves to
      `fn(count: s64, price: Price)`. `(_ != _)` is `Equatable`'s default from `(_ == _)`, and `(_ < _)`, `(_ <= _)`,
      `(_ > _)` and `(_ >= _)` are `Ordered`'s defaults from `compare`, R-223, so an order is consistent unless a type
      overrides one on purpose. A library may use a new symbol: two or more of `+ - * / % < > = ! & ^ | ~`, a `:` before
      them, as in `:>`, R-257, and `$` between two of them, as in `<$>`, so `$T` still binds, never one the language
      keeps, `=`, `:=`, `->` or `//`, nor `|>`, which only `language/core` declares, R-218; `?` stands in a name only as
      `(_?)` and `(?_)`. The single characters `+ - * / % < > ! & ^ | ~`, and `..` and `..=`, which hold a `.`, are
      `language/core`'s symbols outside that rule; any scope may overload them, R-186, and none may declare another
      single-character symbol or another symbol holding a `.`. A symbol binds by the precedence group its declaration
      joins, `@precedence(group)`, R-269, and R-257 decides fixity from spacing. Any constant so named may carry the
      mark, `@precedence(.add) const (_ <+> _) := join;` included, whether its value is a function being typing's to
      judge. The compound assignments are R-116's fixed list, each calling its operator, `a += b` being `a = a + b`. A
      symbol is seen where its declaring scope is imported, R-222. Never redefined: `and`, `or` and `not` over `b8`, of
      which `and` and `or` short-circuit, R-101, `=`, `.`, prefix `&` and prefix `*`, `|>` and `is`. The use is a plain
      call: go to definition, the debugger and `std/check` see the function. A `(_ == _)` a type attaches is the
      decision a struct's equality needs, R-110. An operator use's candidates are the operators attached to its
      operands' types, every operand's and not only the first's, seen as R-222 says, and the free operators visible
      where it stands, an operand of type `*T` or `*mut T` bringing `T`'s attachments as a receiver does, R-185, R-283,
      and R-186 picks the one that fits. An untyped literal brings the operators attached to the built-in types of its
      class, which beside an operand of a known type fit exactly or not at all and are never named, so `1 * price` finds
      a `u32.(_ * _)` over a `u32` and a `Price`, and `count + 1` over a `u32` meets only `u32.(_ + _)`. Two operand
      types join, a shift's excepted, R-116, into the one operand type the other widens to, R-031, `u8` to `u64` or
      `s16` to `s32`, an error where neither widens to the other, and widening never chooses between overloads, R-282:
      so `small + wide` over a `u8` and a `u16` is `u16.(_ + _)`, `total * 10 + digit` over a `u32` and a `u8` resolves,
      and `let t: u64 = a * b` over two `u32` multiplies as `u32`, then widens; `u8 + s8` widens neither way and is an
      error, a converted operand picking: no operator over a third type, `(_ + _)` over two `s32`, takes them, only one
      over exactly a `u8` and an `s8`, while two `u8`, or a `u8` and a `u16`, reach it through the second tier of R-282
      where none closer takes them. A call by name never joins its operands; its arguments convert only in the second
      tier of R-282, as those of any call. A distinct type inherits its base's attached operators, R-033, never a free
      one over the base. A free operator over the same operand types as an attached one is legal; a use that sees both
      cannot choose and is the error of R-186, naming both.
- [ ] **R-193** `container[key]` returns what the `(_[_])` operator returns, `?V` for a map. `container[key] = value`
      calls the `(_[_] = _)` operator where the container's family declares it, and otherwise writes through the writing
      `(_[_])`, R-278; the assignment shape takes only the rightmost index, so its left side resolves on its own as a
      place, and an `Option` in that chain is the error "`m[a]` is `?V`, not a place", `m[a]` being the indexing
      expression's source text and `?V` the type its `(_[_])` returns, as written in its declaration. `(_[_] = _)` may
      insert and grow through the allocator the container holds. Running out of memory there traps, R-121. It is the one
      `std` operator that allocates, so its function is marked `@allocates`, the language server marks every use, and a
      `std/check` check, R-246, can forbid it per module: in the modules an executable lists,
      `build.add_executable(builder, .{ ..., allocations_forbidden = .{ "src/mix" } })`, each use of an `@allocates`
      function is the error "`counts[word] = 1` allocates in `src/mix`, which forbids allocation", with the use's source
      text and the module, at the use. Code that must handle the failure calls the attached function, `map.put(key,
      value)!`.
- [ ] **R-110** `==` compares scalars, whole vectors, R-045, enums, distinct types over those, and two `String`s through
      `language/core`'s attached `String.(_ == _)`, comparing bytes; `language/core` also attaches `String.hash` over
      the bytes and `String.compare`, bytewise, which for UTF-8 is code point order, so a `String` is `Equatable`,
      `Hashable` and `Ordered` and keys a `Map`. A raw pointer is outside `Equatable`, `Hashable` and `Ordered`, since
      its address depends on ASLR and arena placement: a map keys on a handle or an index instead, R-187. Two pointers
      compare by address only through `meta.same(left: *$T, right: *T) -> b8`, an intrinsic, R-247, and `==` and `!=`
      over pointer operands read them, R-283, so `a == b` over two elements of slice walks compares the elements; a type
      holding a raw pointer gets no induced `==`, R-237, and compares through its own `(_ == _)`; a `?*T` is tested with
      `is .none` or a pattern. On a struct, union, array or tuple whose parts are all equatable it is induced part by
      part, R-237, unless the type's scope attaches its own `(_ == _)`, R-192, or the type leaves `Equatable` with
      `@not(Equatable)`. `language/core` marks `Slice` `@not(Equatable)`, R-277, so `==` on slices is a compile error,
      since a slice's equality is unclear between address and contents. Floats keep `==`, `!=`, `<`, `<=`, `>` and `>=`
      as operators, comparing as IEEE 754 says, but are no member of `Equatable`, `Hashable` or `Ordered`:
      `language/core` attaches the six operators to each float type, and `==` and `!=` to each float vector, directly,
      so `<` over two float vectors is a compile error as over any vector, R-045, attaches no `compare` or `hash`, and
      marks them `@not(Equatable)`, R-237. So a struct, union, array or tuple with a float part gets no induced `==` and
      cannot be a hash key: it compares its parts with `~=`, R-192, or attaches its own `(_ == _)`. `f32.total_order`,
      `fn(left: *f32, right: *f32) -> Order`, the shape of `compare` and of `meta.address_order`, gives IEEE 754's total
      order, as Rust's `total_cmp` does, so `Ordered` takes it as a `compare` with no adapter, R-223.

### Built-in operations

The scalar operators are `std`'s attachments with the semantics fixed here. Where C's behaviour is a porting trap, as
for signed division, the operator does not compile and a named call chooses.

```nya
let half := visits / 2;
let offset: s32 = -7;
let slot := math.rem_euclid(offset, 3);
let wrapped := small +% 250;
let ready := (count > 0 and open) or forced;
```

- [ ] **R-116** The operators are `+ - * /` on integers, floats and vectors, R-045, the wrapping `+% -% *%` on integers
      and their vectors, R-032, in the groups of `+` and `*`, R-269, `%` on integers, the bitwise `& | ^ ~ << >>` on
      unsigned integers, `& | ^ ~` on a type that attaches them, R-249, the comparisons, on floats too though floats are
      in no comparison shape, R-110, and `in`, which a type attaches, R-192. `/` and `%` on unsigned integers are the
      usual ones, and untyped constants fold as R-261 says. On signed integers, run time or typed constants alike,
      `const X: s32 = -7;` and a `$n: s32` included, they are a compile error naming `math.div_truncate`,
      `math.div_floor` and `math.div_euclid` and their `math.rem_` twins, since C truncates and a port must choose.
      Integer division or remainder by zero traps with kind `division`; float division follows IEEE 754, giving an
      infinity or a NaN, and floats have no `%`. `math.div_ceil` and `math.div_exact` name the other roundings, and
      `math.div_exact` on an inexact quotient traps with kind `division`, a division whose precondition failed. A signed
      type's minimum divided by `-1` traps with kind `overflow` in every `math.div_` function,
      `math.div_truncate(s64.minimum, -1)` included, and every `math.rem_` function gives `0` for it,
      `math.rem_truncate(s64.minimum, -1)` and `math.rem_euclid(s64.minimum, -1)` alike; every division lowers with its
      checks before LLVM's `sdiv`, `srem`, `udiv` and `urem`, so none reaches their undefined cases. A shift's right
      operand never joins its left, R-192: it is any unsigned integer, `std` attaching the shifts over a `$U` that
      requires `Unsigned`, and the result has the left operand's type, so `x << n` with `x: u32` and `n: u64` is a
      `u32`, and a shift by the bit width or more, `n >= 32` there, traps with kind `shift`. An untyped literal right
      operand takes the left operand's type where that is an integer, so `x << 3` over a `u32` shifts by a `u32` and
      `byte << 300` over a `u8` is an error at the literal; a negative literal there is a compile error. Beside any
      other left operand, a struct whose scope attaches the shift, it takes its parameter's type, R-192. An untyped
      literal left operand takes the type the expected type picks among the shifts, R-282, so `let mask: u64 = 1 << n`
      shifts a `u64`; with nothing expected, where the shift is the whole expression and its statement states no type,
      it is an error naming the shifts that fit, one or several, whose `certain` help writes `u64.(1)`. `<<` discards
      the bits shifted out, as Zig's plain `<<` does, and `math.shl_exact` traps with kind `overflow` when a set bit
      would leave. The compound assignments `+= -= *= /= %= &= |= ^= <<= >>=` are statements: `a op= b` is `a = a op b`
      with `a` evaluated once and its value read, before `b`, R-326, so a write of `b` to `a` is overwritten. The list
      is fixed, and any other symbol ending in `=` is an ordinary operator, R-192. `language/core` attaches each
      operator to each scalar type it serves, both operands of that type, `@intrinsic("u32.add") const u32.(_ + _):
      fn(left: u32, right: u32) -> u32;`, R-247, R-256, so the shapes of R-223 see them. A vector with a scalar is the
      vector's attached `(_ * _)` and a free `(_ * _)` over the scalar first, R-045: `f32x2.(_ * _)` over `(f32x2, f32)`
      and a free `(_ * _)` over `(f32, f32x2)`, R-192. Prefix `-` is attached to signed integers, floats and their
      vectors only; on floats it is `float_negate`, flipping the sign, so `-x` of `0.0` is `-0.0`; `-s32.minimum` traps
      with kind `overflow`. A signed value's bits are reached through `math.bits(x)`, the unsigned of its width, and
      `math.shift_right_arithmetic(x: $S, n: $U)` keeps the sign, `S` signed and `U` `Unsigned` as a shift's count is,
      its result of `x`'s type and a count at or past the width trapping with kind `shift`, R-121, so `s32` at a count
      of 31 gives -1 for a negative `x`.
- [x] **R-101** `and`, `or` and `not` are the boolean operators. They take `b8` only, and `and` and `or` short-circuit:
      they are `language/core` templates whose left operand is eager and right lazy, `$right: meta.Code`, R-268, R-275,
      and still never redefined, R-192. `and` and `or` sit in unrelated groups, so mixing them needs parentheses, R-269.
- [ ] **R-268** An operator's pattern may take blocks and patterns: `{_}` marks a block operand and an operand typed
      `meta.Pattern` a pattern. An operand typed `meta.Code` is lazy, spliced as a tree where the body places it, and
      `meta.LoopBody` is lazy code the template's own loop owns, R-271, and `meta.Limit` a whole `limit` clause, R-067,
      the operand behind the word `limit` and no other, written `limit $bound` in the quote; an operand of a plain type
      is eager, evaluated once into a hygienic temporary, and a place stays a place, so `for` over a local array walks
      the array, not a copy. In a template's `quote`, `$name` of an eager operand splices that temporary or place, as
      `$condition` in `if` does, so the operand still runs once. What of it runs, runs before the quote, in the type its
      parameter declares: a value, or the pointer that leads to a place, `*next()` or `node.next.count`, so the place
      stays the one that pointer led to. Every `$name` then means what that value or place means written there by hand,
      on every path, in a loop and as the operand of another template: it reads the place as it stands, writes it where
      the place is one that may be written, and `&$name` points to it, to the temporary of a value and to the bytes of a
      constant, R-113. A block operand splices and is never a closure, so `return`, `?` and `!` in it leave the
      enclosing function, and a `defer` in it is scoped to its arm. An operator whose body is one `quote` is a template:
      a use copies the tree, R-271, and runs no code, and any other macro runs code, R-255, R-274. Prelude operators
      state what their operands need with `requires`, so a `for` over a type with no `walk` is an error at the `for`,
      R-272. A scope declares templates of its own from P1b, seen as R-192 says; any other macro, and a `requires` on a
      template, comes with P5.
- [ ] **R-270** A family is the names one scope declares under one symbol skeleton, `(_[_])`, `(_[_][_])` and so on.
      Within a family the longest name whose signature fits wins, judged by signature, never by body or `requires`, and
      otherwise the parts apply: `grid[row][column]` on an array of arrays is one call, and `grid[1..][0]` falls back to
      a slice, then an index. A family's choice changes the call, never the tree: the fold and `nya format` give the
      same tree before and after checking. A composite must return what its parts chained would, checked where it is
      declared, and past four indexes is an error. Parentheses break a shape: `(cube[i])[j][k]`. An operator whose body
      applies its own shape, unconditionally, to arguments of its own parameter types is a compile error whose fix adds
      parentheses. Two imported scopes that each declare a pattern of one shape, as two `(retry _ {_})`, are an error at
      the import, never at a use, from P2, P1b matching a template declared once, while overloads of one symbol, as `+`,
      choose by type, R-186. The keywords of the core and of `language/core`, the core's `switch` and `loop`, R-267, and
      the prelude's `if`, `for`, `while`, `unroll`, R-275, and `tail`, R-390, are reserved, and a scope redefines a
      prelude one only after `@override_syntax` on the line after its scope line, R-073. Parsing needs no types or
      imports: a form opens at a leading word, a name where a statement or an operand starts that a spaced operand or a
      `{` follows, as `retry` in `retry 3 { send() }`; inside it a name where the expression cannot go on is a word and
      a `{` at depth zero is a block, so a form parses before its declaration is known. The same holds wherever the core
      puts a block after an expression: a `switch` scrutinee and a function type's result. A `case` pattern and its
      guard end at the arm's `:`, R-046. There a `{` at depth zero ends the expression and only a reserved leading word
      opens a form, so `switch shape {` and `-> u32 {` open none. Beside the reserved words of R-122, `limit` among
      them, only a leading word is reserved, so in `while count < bound {}` `bound` is a variable. After a block, a name
      continues the form only on the line of the closing `}`, as in `} else {`, and any name there does, so the next
      statement starts on a line of its own, `if a { b }` and below it `c = 1;`; both on one line are an error, at `c`
      with a fix that breaks the line unless the form assigns itself, `with x = 1 { b }`. A `:` at depth zero behind an
      operand ends the operand and the form: behind it stands one statement that leaves, `return`, `break`, `continue`
      or a call that never returns, R-060, with its own `;`, which a skeleton writes `: _`, as `(if _: _)`, R-275. Such
      a form is a whole statement: it has no value, nests in no other form and goes on with no word, so an `else` behind
      it is an error. Braces behind the `:` are an error whose `certain` fix takes the `:` away, and any other statement
      or an `else` is one whose `certain` fix writes the braces, `if a: b = 1;` as `if a { b = 1; }`. A call that may
      return is the checker's error with the same fix, where no name follows on its line. Used as a value it has no fix,
      since braces give none either. Inside a form only a reserved leading word, `switch`, `loop`, `if`, `for`, `while`,
      `unroll` or `tail`, opens a nested form; any other name is a word of the outer form, so `else if` nests and `while
      ... limit iterations 8 {` has `iterations` as a word. A nested form ends the outer one, as in `else if`. In the
      head of another, where the outer block follows, it stands in parentheses, `if (if a { b } else { c }) { ... }`,
      since its last block would read as the outer one's: in the condition of an `if` or `while`, in what a `for` walks,
      in the value of an `if let`, and behind an operator there, in a scrutinee and in a guard. A marked block and a
      `quote` stand there in parentheses too. Without them it is an error at the form whose `certain` fix writes them,
      on whichever line the outer block starts. A `switch`, an `if` or a `loop` that is the whole scrutinee, or a whole
      condition of a guard, needs none, R-046. Outside a head the reserved forms and blocks, a marked block and a
      `quote` among them, stand behind an operator as they stand alone, R-061, and a form that a program declares stands
      there in parentheses, a name behind an operator being an operand. `in` ends an operand inside a form and is a word
      there; elsewhere it is the operator `(_ in _)`, so a membership test in a `for` operand takes parentheses, `for x
      in (a in b) {`. `let` starts an operand in a form and in a value, for `if let`, `while let` and `let ... else`,
      and `requires` may follow a binding's value. A use's skeleton writes `{_}` for a block and `_` for any other
      operand. A block also matches a declared `_`, so `} else { ... }` uses `(if _ {_} else _)`; a declared `{_}`
      matches only a block. The longest declared skeleton that fits wins. A hole parses as an expression that admits
      pattern forms, read as a pattern once resolved; a trailing hole, as `else _`, parses as the loosest expression, so
      parsing needs no declaration; a declared group tighter than that is checked after the fold, an error asking for
      parentheses. No pattern starts with `_ {`, a `let ... else` value ends in `}` only inside parentheses, and a `[`
      after a space opens a capture list, never an index, R-066. Operator declarations stand at top level and never come
      from a macro, and the table is built from their heads, so a body edit leaves importers parsed and the language
      server keeps a file's last good table.

### Binding and fixity

Precedence is declared, as in Swift: named groups, each tighter than some others, form a graph that `language/core`
declares, and an operator joins one. Fixity comes from spacing. The parser keeps a chain flat and a syntax-only pass
folds it, so every expression parses alone. Operators from unrelated groups need parentheses.

```nya
// Trimmed from `language/core`.
pub const PRECEDENCE := meta.precedence_groups(.{
    .multiply = .{ higher_than = .{ .add } },
    .add = .{ higher_than = .{ .shift } },
    .shift = .{ higher_than = .{ .range } },
    .range = .{ higher_than = .{ .annotation }, associativity = .none },
    .annotation = .{ higher_than = .{ .pipe } },
    .pipe = .{ higher_than = .{ .compare } },
    .compare = .{ higher_than = .{ .equal }, associativity = .none },
    .equal = .{ higher_than = .{ .test }, associativity = .none },
    .test = .{ higher_than = .{ .not } },
    .bit_and = .{ higher_than = .{ .bit_xor } },
    .bit_xor = .{ higher_than = .{ .bit_or } },
    .bit_or = .{ higher_than = .{ .not } },
    .not = .{ higher_than = .{ .and, .or } },
    .and = .{},
    .or = .{},
});

// Close within a relative and an absolute tolerance, as Python's `math.isclose`, so `~=` holds near zero and at scale.
@precedence(.compare)
const f32.(_ ~= _) := fn(left: f32, right: f32) -> b8 {
    return math.close(left, right);
};

let close := 0.1 + 0.2 ~= 0.3;
let empty := xs |> iter.count() == 0;
let lines := rows |> iter.collect(memory)!;
let first := x!.bytes();
x = -1;
```

- [ ] ~~**R-123** Binding is decided by the operator alone, R-192, tightest first: postfix operators, calls, fields and
      indexing, `?` and `!` among them whatever their first character, R-036; prefix operators; then infix operators by
      the first character of their symbol, as in Scala.~~ Dropped 2026-12-20: precedence is a graph of named groups an
      operator declares, R-269; first-character rows ranked unrelated operators. `a + b << c` and `a < b == c` now
      parse; `and` and `or` still never mix, and `a < b < c` is still an error.
- [ ] **R-269** Precedence is a directed acyclic graph of named groups. `language/core` declares its groups with
      `meta.precedence_groups(.{ ... })`, each entry naming the groups it is `higher_than` or `lower_than` and its
      `associativity`, `.left` by default, `.right` or `.none`; the argument is a literal the syntax pass reads without
      running code, whose keys are the groups' names behind a `.`, `.multiply = .{ higher_than = .{ .add } }`, a form of
      this literal alone. An operator joins a group with `@precedence(group)` on its declaration. A new infix symbol
      without one is an error at its declaration; a further overload keeps the symbol's group; one symbol has one group
      in the whole program, and declaring it in a second is an error naming both. A group's name is qualified by its
      declaring scope, `types.alternative`, so two libraries' groups never collide by name; a file names an imported
      group through the constant that binds its declaring scope, as any other name, R-238, `const ops := scope
      "groups";` then `@precedence(ops.combine)`, and messages write it under the declaring scope's stated name, and a
      library may put a new symbol into an imported group. A library may add a group placed against imported ones, `.{
      lower_than = .{ .add }, higher_than = .{ .compare } }`, never a relation between two imported groups, and a group
      that would close a cycle is an error where it is declared. `language/core`'s order, tightest first: `multiply`,
      `add`, `shift`, `range`, `annotation`, `pipe`, `compare`, `equal`, `test`, then `not`; `bit_and`, `bit_xor`,
      `bit_or`, then `not`; and `not` above `and` and `or`, which are unrelated; `std/types` places the tower's groups,
      R-375. A group's name in the literal and in `@precedence(group)`, `.and`, `.or` and `.not` among them, is a member
      of a type the compiler supplies, R-401, which no source declares. The table below gives each `language/core`
      symbol its group; `annotation` holds none of them and is the group for a library's conversion operators, as a
      parser's `:>`. So `a + b << c` and `a < b == c` parse, `< > <= >= == !=` do not chain, and `xs |> iter.count() ==
      0` compares the count, R-218. Two adjacent operators from groups with no path between them are an error whose fix
      adds parentheses: comparison and bitwise, `a & m == 0`, or `and` and `or`. A prefix or postfix operator without a
      group, calls, fields, indexing, `?` and `!` bind tighter than every group, R-036; one with a group stays in the
      flat chain and folds at its group, so with every `..` form in `range`, `length + 2..` is `(length + 2)..` and `not
      a == b` is `not (a == b)`. As in Haskell, a grouped prefix right of a tighter infix, or a grouped postfix left of
      one, is an error offering parentheses: `a == not b`, `x * ..n`. The parser keeps a chain flat, and a syntax-only
      query folds it with the groups read from imported files, so a parse survives a missing import or an import cycle,
      R-024. Assignment is a statement and has no value; inside a form operand, as `with context.clock = &mut simulated
      {`, `=` folds in a built-in group looser than `and` and `or`, and nowhere else.

| group        | `language/core` symbols                                                                |
| :----------- | :------------------------------------------------------------------------------------- |
| `multiply`   | `*`, `/`, `%`, `*%`                                                                    |
| `add`        | `+`, `-`, `+%`, `-%`                                                                   |
| `shift`      | `<<`, `>>`                                                                             |
| `range`      | `..` and `..=`, infix, prefix and postfix                                              |
| `annotation` | none                                                                                   |
| `pipe`       | `\|>`, R-218                                                                           |
| `compare`    | `<`, `>`, `<=`, `>=`                                                                   |
| `equal`      | `==`, `!=`                                                                             |
| `test`       | `in`, `is`                                                                             |
| `bit_and`    | `&`                                                                                    |
| `bit_xor`    | `^`                                                                                    |
| `bit_or`     | `\|`                                                                                   |
| `not`        | prefix `not`                                                                           |
| `and`, `or`  | `and`, `or`                                                                            |
| no group     | prefix `-` and `~`, postfix `?` and `!`, binding tighter than every group, R-036       |

- [x] **R-257** Spacing decides an operator's fixity, as in Swift. A run of symbol characters is one token, resolved by
      its whole name. An operator touching only its left operand, or followed by `.`, is postfix; one touching only its
      right operand is prefix; one spaced on both sides or on neither is infix. So `x!.bytes()` is the postfix `!` and
      `x = -1` is `=` and a prefix `-`. A run that names no operator in scope is an error, `x=-1` reading as `=-`, whose
      help inserts the space, `x = -1`, R-141. The help is `certain` where the run splits into operators in scope in one
      likely way, and `suggested` where two readings are likely: `a&&b`, `a**b`, the statement `x<-1;` and the argument
      `f(x=-1)`. `nya format` spaces every infix operator on both sides, R-004, so formatted code never leans on the
      unspaced case. What no operand ends with, `[`, `(`, `{`, `,` and `;`, counts as space on an operator's left, and
      what no operand starts with, `]`, `)`, `}`, `,` and `;`, on its right, and so does the `:` of an arm or a form
      there behind an operator that touches its operand, `if ask()!: return;`, so `{-x}` is a prefix `-`, `[1..]` is
      postfix, `[..3]` prefix, `[1 .. 3]` infix, and `..` with no operand on either side, as in `[..]`, is the nullary
      `(..)`, R-278. The names `(_ ..)`, `(.. _)`, `(..)` and the type postfix `(_[])`, R-277, follow the same rule. The
      symbol characters are `+ - * / % < > = ! ? & | ^ ~`; `.` joins a run only after a leading `..`, and `:` leads a
      run when a symbol character touches it, as `:>`, while `x: T` and `:=` stay. A `.` touching its left operand is
      member access; one spaced on its left starts an operand, `.name` or `.{`, so `case .some(x)` reads `.some` as an
      operand and a chain is never broken before `.` onto a new line, which `nya format`, breaking at `|>`, never does.
      After `.` any word is a field name, keywords included, as `game.last.or(now)`, and a tuple field is an integer,
      `pair.1`.

## Types and their tools

### Scalars, layout and marks

The wide and storage scalars follow the integer rules. Layout is stated where an ABI, a cache line or a file format
needs it. Bit sets are a library over enums.

```nya
@serialized
const SaveFormat := enum u8 {
    text = 1;
    binary = 2;
};

const Permission := enum u8 {
    read;
    write;
    execute;
};
const Permissions := flags(Permission);
```

- [ ] **R-199** `u128` and `s128` follow the integer rules of R-030 to R-032. `f16` is a storage type, alone and in
      vectors such as `f16x4`: it converts to and from `f32` through `std/convert` and has no arithmetic. It is a float
      type for literals and constants only: `language/core` attaches `FloatLiteral` and `IntegerLiteral` to it, R-310,
      so `let half := f16x4.{ 0.5, 0.5, 0.5, 0.5 };` compiles, the narrowing done at compile time by R-262's rules, so a
      decimal float rounds to nearest even and an integer literal `f16` cannot hold exactly, `2049`, is `.inexact`, and
      `Float` holds every float type but `f16`.
- [ ] **R-232** `@align(64)` on a type or a field sets its alignment, honoured by the arenas and by `meta.type_info`,
      for cache lines and wide vectors. A library, `std/cpu`, not the language, names each target's intrinsics, R-247,
      `cpu.x86.popcnt`, `cpu.arm.crc32`. `build.target`, R-197, is a `build.Target`, a struct of `arch: build.Arch`,
      the enum `.x86_64 .aarch64 .riscv64 .wasm64`, `os: build.Os`, the enum
      `.linux .windows .android .none .web`, and `features: Slice(*cpu.Feature)`, the CPU features the build may
      assume, so `cpu.Feature.avx2 in build.target.features` is a compile time test. `cpu.has(.avx2)` tests a feature at
      run time once at startup, so one executable carries a portable path and a fast one chosen by `if`, R-197.
      `cpu.has` reads `context.environment.platform`, R-200, so a simulation fixes the features it sees and a seed
      replays the same path on another machine. A simulation states them as data, `sim.platform(.{ seed, features = .{
      .avx2 } })`, `features` a `Slice(*cpu.Feature)` as `build.Target` holds them, so a seed replays a feature set
      other than the build's. The intrinsics keep their operation's types, `cpu.x86.popcnt(value: u64) -> u64`.
- [ ] **R-329** Each type has its valid bit patterns: a `b8` is `0` or `1`, a closed enum one of its values, a union tag
      one of its variants, a `?*T` any address, a `char` a Unicode scalar value, never U+D800 to U+DFFF nor past
      U+10FFFF, a type declaring `@niche(value)` every pattern of its field but that value, R-330, and any other scalar
      or vector every pattern. A value crossing in from C, `meta.cast`, deserialization or `push_uninitialized`, R-328,
      is validated where it is first read as its type, in every build, trapping with kind `tag`, R-121, and the backend
      puts no `range` metadata on such loads. A value outside its patterns that no such read guards is illegal
      behaviour, R-325.
- [ ] **R-330** A plain struct lays out in declaration order with natural alignment and C's padding rule; its `b1`
      fields fill one unsigned word, the smallest of `u8` to `u64` that holds them, at the offset of the first `b1`
      field, from bit 0 in declaration order; the 65th starts a new word. Tuples and union payloads pack `b1` parts the
      same way, R-239; a union is its tag, then one payload area at the largest alignment of its variants' payloads,
      every variant's payload at that offset and the area as large as the largest payload, and an anonymous union,
      R-213, then its `error.Trace` at that struct's alignment, the whole padded to its largest alignment; a variant's
      bytes past its own payload are padding; and the only niches are the null address of `?*T` and `?c_fn(...)`, R-254,
      and one value a type declares, `@niche(value)` on a distinct integer type or a struct whose first field is an
      integer, the niche being that field's value, which `?T` then uses as `.none` at no extra byte. That value is not a
      value of `T`, so constructing it traps with kind `tag`, and where a literal writes it, it is a compile error. A
      write to the field through a value of `T` or through a pointer to one, `key.index = 0`, plain or compound,
      constructs a value of `T` too. A write through a pointer to the field alone, `&mut key.index`, a `*mut u32`, does
      not know `T` and is not checked: the niche written there is a value outside the patterns of `T`, R-329, and
      reading it as a `T` is illegal behaviour, R-325. Reordering for size is the mark `@layout(.packed)`, never
      implicit, which sorts the fields stably by alignment, largest first, declaration order among equals, the `b1`
      fields packed into one word placed as a field of that word's alignment, so `meta.type_info`, R-225, gives the same
      offsets on every executor and target. Padding has no value: nothing reads it but a byte copy, and a copy of a
      value moves its padding bytes as they are. A type is at most 2^61 - 1 bytes, so its bits fit a `u64`, and 2^31 - 1
      on a target with 32-bit pointers, R-012, so a distance within one fits an `s32`. An array there has
      at most 2^32 - 1 values, whatever their size, so a `u32` holds its count. A type past either is one error at the
      name of the first declaration whose parts each have a size, never at a type that holds it. An instance of a type
      constructor has no declaration of its own, so the function that holds one, or that reads a part of one behind a
      pointer or steps over one, has the error, and a pointer to one that is only passed on is none. Where the arguments
      of a generic function are such a type or lead to one, through pointers, `?`, tuples, arrays, slices, the types of
      a function value, what a literal captures or what a type constructor holds of its arguments, each function that
      names that instance has the error in its place, whether it calls it or passes it as a value. An argument that a
      type constructor never holds leads nowhere, and what a declaration writes behind a pointer of its own is the error
      of each function that reads it. The values one function keeps on its stack take at most 2^31 - 1 bytes on every
      target, an error at its name past it; a larger value is reached through a pointer.
- [ ] **R-331** `meta.bytes(&value)` views a value as a `Slice(*u8)`, and `meta.bytes_mut(&mut value)` as a
      `Slice(*mut u8)`, only for a type in the induced shape `Plain`, R-237: no padding, no pointer and every bit
      pattern valid, R-329, so `u32[4]`, `f32x4` and a padless `@c_layout` struct are members and a struct with an enum
      or `b8` field is not. A file format or a GPU upload reads and writes bytes this way, without `meta.cast`. A `char`
      and a type declaring `@niche` are not `Plain`, since not every pattern is valid: a file format reads their field
      and checks it, `char.from` or the type's own checked constructor, R-108, R-379.
- [ ] **R-233** An enum marked `@serialized` states every value, `enum u8 { idle = 0; running = 1; }`, so reordering it
      cannot change a save file. `@deprecated("use window.create")` warns at every use and fails `nya check release`,
      R-144. `build.add_library(builder, .{ name = "tour", root = "src/lib.nl", kind = .shared })` takes the options
      `build.add_executable` takes and writes a shared library whose exports are the `@c_export` functions,
      `out/bin/libtour.so` on `linux` and `tour.dll` on `windows`, beside its `.ni` and the header of R-227, R-288, and
      `build.link_optional(builder, .{ name })`, in the same form, loads a library at run time when present, for Steam,
      whose library comes from the developer's own SDK and lies beside the executable, R-405, and the Android activity.
- [ ] **R-204** A library, `std/flags`, not the language: `flags(E)` is the set over any enum `E` of at most 64 values,
      one bit per value in declaration order, held in the smallest unsigned integer that fits, or in a stated one,
      `flags(Permission, u32)`, where the layout is an ABI or a file format, an instance of the `@opaque` struct
      `Flags(E, Word)`, R-071. So one enum names a single choice and its set alike, `const Permissions :=
      flags(Permission);`. `.{ .read, .write }` builds a set through its `(.{ _ })` hook, R-249, R-280, `.{}` is empty
      and `Permissions.all` full; `| & ^ ~` combine as attached operators, R-249; `~set` is the set of the values not in
      `set`, `Permissions.all ^ set`, so a set never holds a bit that names no value; `.execute in set` tests one,
      R-192, and `set <= other` is the subset order, partial like the inclusion of shapes. `set.count()`,
      `set.with(.execute)`, `set.without(.execute)` and `for value in set`, in declaration order, are attached
      functions, R-185. A set is equatable, hashable, formattable and serializable by R-237, read and written as its
      value names, `.{ .read, .write }`, the empty set as `.{}`, never as a number, so a file survives values added to
      the enum, but for `.ns`'s binary form, whose schema names each bit, R-409; `{set}` and `{set:?}` print the same
      form, its values in declaration order, R-209. A `switch` over a set is an error the library's check reports,
      R-246. That it needs nothing more is the acceptance test of R-071, R-237, R-246 and R-249.

### Reflection and induced shapes

A type is described at run time by a constant, and a value whose type is learned at run time is reached only through a
checked cast. Hashing and equality are induced from the parts.

```nya
const value_describe := fn(value: meta.Any) {
    if let .some(entity) := meta.cast(Entity, value) {
        io.println(f"an entity with {entity.health} health");
        return;
    }
    let info := value.type_info;
    io.println(f"a {info.name} of {info.size} bytes and {info.fields.count} fields");
};
```

- [ ] **R-225** `meta.type_info(T)` is a constant describing `T` at run time: name, size, alignment, fields with their
      offsets, marks and tags, its own marks and tags, variants, and element types. Its members are those words as full
      names: `name`, `size`, `alignment`, `marks`, `tags`, `fields`, each with `name`, `type_info`, `offset`, `marks`
      and `tags`, `variants`, each with `name`, `type_info`, `marks` and `tags`, and `element`, a `?*meta.TypeInfo`, the
      element type of an array, slice, vector or pointer. Its `name` is the type's stable symbol, R-025: `main.Entity`
      for `Entity` declared in `scope main`, `u64` for a scalar, and an instance with its arguments,
      `overview.Stack(u32, 8)`. `meta.Any` is a pointer and its `type_info`, built only by `meta.any(&value)` and read
      only by `meta.cast(T, any) -> ?*T` or by walking its `type_info`, so an inspector, a save file, an undo log or an
      edit by path works on values whose type it learns at run time, and no value is reinterpreted without the check.
- [ ] **R-226** A library, `language/core`, not the language: `Hashable` is the shape of types with `const
      Hashable.hash: fn(value: *Self, hasher: *mut hash.Hasher);` attached, R-223, and `Equatable` of those with `(_ ==
      _)` attached, R-110, except the float types, which keep `==` as an operator outside the shape, R-110.
      `hash.of(value)` hashes any member with the default hasher. Both are induced, R-237, never over a float, R-110: a
      struct, union, array or tuple whose parts are all hashable is hashable, so `Map(Key, Value)` takes a struct key
      with no code, and a key with a custom identity says so in one attached function. A raw pointer is not hashable,
      R-110. A `Map` or `Set` iterates in insertion order with O(1) removal, as Python's compact dict does, and
      `map.get_or_put(key, default)` returns a `*mut V`. `std/map` declares `Map(K, V)` and `std/set` declares `Set(K)`,
      each imported by its path, `scope "std/map"`, and made by `.create(memory)` or by `.{}`, which captures
      `context.allocator` as `DynamicArray` does, R-277, so the prelude of R-258 stays unchanged; a `Map` has `put(key,
      value) -> Result(void, arena.OutOfMemory)`, `get(key) -> ?V`, as `m[key]` gives it, R-193, `contains(key) -> b8`,
      `remove(key) -> ?V` and `walk`, and iterates as a tuple of pointers, `for (key, value) in table`, the key a `*K`
      and the value a `*V`, R-278. A `Map` or `Set` hashes with SipHash-1-3 under a key of 128 bits, `context.hash_key`,
      R-200, its creation site mixed in, so whoever chooses the keys of a request cannot choose where they collide.
      `std/start` draws the key once per process from `context.entropy`, before `main`; where the system gives none it
      hashes the clock, the process id and an address into one and logs a warning that the key may be guessed. A
      simulated context, a test's and that of compile time code hold the constant `hash.KEY_FIXED`, so a run replays, no
      map draws from `context.random`, and adding one shifts no draw. A map compares its key with the context's at every
      growth and files its entries again where they differ, so one built at compile time, R-070, is read as it is and
      takes the process's key when it first grows. The order of iteration never depends on the key. `map.Map(u32,
      Place).create(.{ memory, hashing = .fast })`, and a `Set`'s the same, hashes with the unkeyed hash of `hash.of`
      instead. `hashing` is a `hash.Hashing`, `.keyed` unless stated, and stays the table's for good. `.fast` is unsafe
      where a stranger can choose the keys, who can then make them all collide, so it is for keys the program makes
      itself. `hash.of` is unseeded and stable, the same on every run, so it is the one hash a program stores or sends;
      it does not withstand chosen keys, and a map's own hash is never handed out. That it needs nothing more is the
      acceptance test of R-223 and R-237.

### Context

The context replaces every global of a C program with one struct per thread. No signature names it; the tools show which
fields a function reaches.

```nya
#context.State
const TourState := struct {
    clicks: u32 = 0;
    best_score: u32 = 0;
};

#context.Field.{ name = "counters" }
const Counters := struct {
    frames: u64 = 0;
};

const click := fn() {
    context.state.clicks += 1;
};

with context.allocator = memory {
    let mut socket := Socket.create(3);
    defer socket.close();
}
```

- [ ] **R-200** Every function sees `context`, a pointer to the calling thread's `std.Context`, one struct declared in
      `std/context` that holds everything a C program reaches through globals, and a field each library adds by tagging
      its own struct `#context.Field.{ name = "ui" }`, the tag naming the field, as Jai's `#add_context` does, so
      `context.ui` is the UI library's. `with context.allocator = memory { ... }` stores into the field in place for one
      block and restores it at the block's exit, a `defer`, R-056, so a closure or a stored `*Context` sees the
      replacement while the block runs. A `with` takes one assignment, and two replacements are two nested ones. The
      pointer reaches each function as a hidden parameter, never through thread-local storage; only entries from C,
      callback trampolines and the crash capture, R-315, read it from a per-thread slot, which on `none` is a register
      the target names, `tpidr_el1`, the `gs` base or `tp`, set by the entry the program writes and documented by
      `std/os/none`. A thread does not inherit its parent's context whole: `thread.start` and `workers.spawn` take an
      options struct, `.{ name, context }`, before the function the thread runs, R-250, its `context` the new thread's,
      built by the caller with `context.for_thread(.{ ... })`, which keeps the parent's effect tables, R-224, as `with`
      replaced them, so a simulated program stays simulated on every thread, gives the thread an arena of its own as
      `allocator`, with the capacity of the starting thread's, and a fresh `temporary`, both made by `thread.start`,
      gives `random` a child generator split from the parent's by the new thread's index, so the streams differ and are
      fixed by the seed, never by start order, keeps the parent's `environment`, so a thread started in a simulation
      sees the simulated platform, gives `logger`, `profiler` and `live` those of `context.defaults`, the one record of
      the program's observers that all its threads share, never what a `with` of the parent had put there, whose block
      may end before the thread does, R-188, keeps the parent's `defaults`, so a sink set in it, R-265, holds on every
      thread started after that and one list shows what the whole program holds open, R-432, keeps the parent's
      `hash_key`, so a map crosses threads as it is, R-226, starts every other field from its defaults, carries none of
      the parent's other `with` replacements, and sets only what the call names, such as `logger`,
      `context.for_thread(.{ logger = own })`, or `state`, the struct the program tags `#context.State`, passed as a
      value that must be `Sendable`, R-250, usually a struct of `Mutex` handles, or the call is a compile error. Mutable
      data both threads write lives in a `thread.Mutex(T)` handle, R-235, that the creator passes. A pool, a job system
      or a server's workers take one such context in their options, `.{ context = context.for_thread(.{ ... }) }`, and
      each worker starts from a copy of it with an `allocator` and a `temporary` arena of its own. `join` hands the
      arena `thread.start` made as `allocator` over to the `context.allocator` of the thread that joins, `adopt`, R-188,
      which cannot fail; one the call named stays its owner's: what the thread allocated, a container it grew first,
      R-277, among it, stays valid as if the joining thread had pushed it there, and the container may grow again on
      that thread. A worker of `thread.group`, and so of `iter`'s parallel folds, follows the same rule, its arena
      handed over at the end of the block, and so does a pool's or a server's worker when the pool or the server ends. A
      thread that is never joined keeps its arena until the process ends. An arena takes pushes from one thread at a
      time, so sharing one is asked for by name, `context.for_thread(.{ allocator = memory })`, by a caller that sees to
      it that no other thread pushes into `memory` until the join; the race detector of R-297 reports one that does. An
      `allocator` named in the context a pool or a server takes is refused with kind `assert`, R-121, where more than
      one worker starts from it. A container that several threads grow under one lock, R-235, is created with an arena
      named for it and used under that lock alone, since otherwise it keeps the arena of whichever thread grew it first.
      A test or a simulation gives its own. Before `main` and before each test, every field starts from its struct's
      defaults, R-117, and the environment from the process, or from the test's own. Context fields lay out ordered by
      the stable key of their declaring scope, R-025, so entry from C and the crash capture read them by offset, and a
      patch that adds or removes a field reruns `main` under `nya watch`, R-029. The context is the one state not passed
      as a parameter, and every function reaches it without naming it: no signature lists it and nothing propagates
      through callers. The language server shows on each function the context fields it and its callees read and write,
      and `nya query context` lists them, so the dependency is seen without being written. The field list is a library,
      `std/context`, not the language: `context.environment` is the program's start: `program`, the name it was started
      under, argv's first entry; `arguments`, the rest of argv; `variables`, the environment variables; `executable`,
      the path of the running file; `working_directory`; `process_id`; and `platform`, the operating system,
      architecture, CPU features, page size and processor count, R-232. Beside it stand `context.allocator`, the default
      arena, and `context.temporary`, a scratch arena reset per frame or request; the observers `context.logger` and
      `context.profiler`, and `context.live`, the list of what the program holds open, R-432, `context.allocations`, the
      ledger of who holds how much memory, and `context.crashing`, the state the crash capture of R-208 was given at the
      start, and `context.defaults`, a `*mut` to the record of the `logger`, `profiler` and `live` that threads start
      with, whose type is `@synchronizes`, R-250, so one thread may set a field while another starts a thread, and which
      a test and a simulation replace by one of their own, so that they see what their threads log, trace and open, and
      which ends only once those threads have, while the crash handler is only the one `@crash_handler` function, R-121,
      never a context field; `context.random`, the seeded generator, and `context.entropy`; `context.hash_key: (u64,
      u64)`, the key of every `Map` and `Set`, R-226; the effect tables of R-224 and the registries of R-263;
      `context.thread`, the index and the name of the thread that owns this context, `main`'s and each started thread's
      from its first instruction; and `context.state`, the one struct the program tags `#context.State`. A program reads
      its arguments as `context.environment.arguments` and nowhere else, so a test runs `main` with any command line.
- [ ] **R-315** nya's calling convention passes `context` to every nya function as an implicit first parameter in a
      register, as Odin does, and no signature shows it, R-200. A `@c_import` call passes none. One thread-local slot
      per thread holds the pointer only for entry from C, a `@c_export` function or a callback trampoline, R-227, and
      for the crash capture, R-208, so a function that reads the context pays no target's thread-local cost, Android's
      emulated one included. `thread.start` and `workers.spawn` set the slot of the thread they start.
- [ ] ~~**R-220** A function constant's capture list, R-053, names the context the function reaches:
      `const counter_describe := fn[mut context.state](view: *mut window.Window, pass: ui.Pass) { ... };`. A name reads,
      a `mut` name writes, and a path narrows it, `[mut context.state.clicks]`. Entries combine,
      `[context.state, mut context.state.seen]` reads the whole state and writes one field. It must list `context.state`
      and every context field that changes what the program computes, the allocator, the random source, the registries
      and the effect tables of R-224; the logger, the profiler and the crash handler, which only observe, need no entry.
      A list covers its callees: calling a function whose list reaches more is an error naming the missing entry, so
      every signature on the path shows the effect, and `nya fix` writes the lists. A function passed as a `$` argument
      or registered keeps its list in its type, and a registry call reaches the union of the lists registered under its
      signature. `with`, R-200, writes the field it replaces. No list means the function reaches no context, so it
      depends on its parameters alone.~~ Dropped 2026-12-18: a declared function has no capture list and reaches the
      context unnamed, R-200. A capture list names locals only, R-053.

### C interop

C functions are declared where they are used, with their types, and C calls back only into marked exports. A nullable C
pointer is `?*T`.

```nya
@c_import(.{ library = "c", symbol = "strlen" })
const c_string_length: fn(bytes: *u8) -> u64;

@c_layout
const Version := struct {
    major: u16;
    minor: u16;
};

@c_export("nya_tour_version")
pub const version_get := fn() -> Version {
    return .{ major = 0, minor = 1 };
};
```

- [ ] **R-057** A C function is declared where it is used, as Jai's `#foreign` does: a typed constant with no value,
      marked `@c_import`, `@c_import(.{ library = "c" }) const getenv: fn(name: *u8) -> ?*u8;`. The symbol is the
      constant's name unless `symbol` names another; one that is empty, holds a blank, a parenthesis or anything but
      printable ASCII, starts with `.`, the assembler's labels and sections, with `llvm.` or with `__nya_`, the
      compiler's own functions, or is `main`, the C `main` around the program's own, is an error at the symbol, or at
      the mark that states none. The library is one `build.nl` links, R-013, one `nya` ships, R-403, or the platform's C
      library in a single file. A call uses the C calling convention. A C function that takes further arguments states
      `variadic = true`, `@c_import(.{ library = "sdl", variadic = true }) const SDL_Log: fn(format: *u8);`, its type
      holding the fixed parameters alone. A call then takes any number of arguments behind them, each of a type C can
      pass, promoted as R-303 says, an untyped literal taking R-261's default. Such a function is only called by its
      name: as a value, or in a `c_fn`, it is an error, since that type could not say it. A C pointer that may be null
      is `?*T`, R-254, and a string literal passes as `*u8` as it is, R-106. One C symbol may be imported under two nya
      types when both have the same C ABI on the target, as `write` over a `*u8` and over a `*Header`; two that C would
      pass differently, in other registers, in other bytes, or one of them variadic, are an error naming both imports,
      whether a program calls them or not, R-197. On `wasm64-web`, R-285, an object types each function it imports, so
      there a pointer and an integer differ too. Every `@c_import` is an effect a grant names, those of the `std`
      modules R-130 lists excepted: a module that reaches one is granted its library as `"c/<library>"`, so a simulation
      lists every C call and swaps or fixes it. An `@c_import` is a constant like any other, so `const world_step :=
      box2d.b2World_Step;` names the same function, its call the same direct call with the same effect. A symbol a
      library exports and no header declares is declared by hand where it is used, its types the binding's,
      `@c_import(.{ library = "box3d" }) const b3GetWorldFromId: fn(id: box3d.b3WorldId) -> ?*mut b3World;`, a type no
      header declares `@opaque`; nothing checks such a signature, R-325. A constant that C defines, an `extern const`
      variable, is imported as a function is, `@c_import(.{ library = "c" }) const answer: c_int;`, from P8 on.
- [ ] **R-058** A function marked `@c_export("symbol")` is callable from C, and a struct marked `@c_layout` has C
      layout, computed as clang lays out the same struct for the target, R-303. A `@c_layout` struct with a `b1`
      field is an error, since C bit-fields exist only in a `.ni` as `bits(n)`, R-227, R-239, and so is one with no
      field or a zero-sized field, since C forbids an empty struct and C++ gives it size 1. A `@c_union`, R-227, holds
      members under the same rules.
- [ ] **R-201** A function marked `@c_export` has a value of type `c_fn(fn(...) -> R)`, a type constructor over a
      function type, which passes only to `@c_import` parameters of that type, so C can call back into the program. The
      call graph lists every such function as a root. Under ORC a `c_fn` is the fixed address of a per-slot trampoline
      that jumps through the function's slot, R-019, so C may store it across patches; a changed signature reruns
      `main`, R-029. In a constant it is stored by stable symbol, R-290. A `c_fn` C returned or stored is called as a
      function is, `draw(user, count)`, through the C calling convention, R-303, the optional one a header's pointer
      binds as, `?c_fn(...)`, R-304, by a pattern first. Nothing says what it reaches, so its call has the effects of an
      unknown C function: the module that makes it is granted a C library, R-130.
- [ ] **R-227** `nya bind header.h` writes the `.ni` interface of a C header to `vendor/<header stem>.ni`, `nya bind
      physics.h` writing `vendor/physics.ni`, checked in and reviewed like code, those of the shipped libraries standing
      under the toolchain's `lib/bindings/`, R-403, and `build.c_header(executable, path)` writes the C header of every
      `@c_export` function and its types. A `.ni` may declare `@c_union` untagged unions and `bits(n)` bit fields, and
      only there: a program reads a union through `meta.c_union_read(T, value)`, so `SDL_Event` is read without a cast,
      and a bit field by its name, and the binder writes no accessors for either. `T` is the type of one of the union's
      members, and any other an error at it: which member C wrote is unchecked, and a member read converts as any value
      does, an integer to its enum by `E.from_value`, R-037. `@c_promoted` before a field, `@c_promoted anonymous_0:
      ufbx_vec3_anonymous_0;`, makes the members of the type it holds usable as the struct's own, as C does with an
      anonymous union, so `value.x` is `value.anonymous_0.x`: the same place, for reading, writing and `&`, and through
      a `@c_union` as unchecked as `meta.c_union_read`. The binder writes it on each anonymous union and struct of C. It
      stands only in a `.ni`, on a field of a `@c_layout` struct or a `@c_union` whose type is, by value, one of the
      two, and is an error at the mark elsewhere. A name is looked up among the struct's own fields first, the marked
      one among them, then among the members of its marked ones, through any depth; two promoted members of one name, or
      one named as another field, are an error at the later mark. A struct literal and `meta.fields` know the marked
      field alone. A C callback binds its context where it is registered: `c.callback(function, context)` makes a `c_fn`
      trampoline that installs that context, from a slot the trampoline owns or C's user data pointer, before the nya
      body runs, so an audio callback registered inside a simulated block stays simulated. It runs with that context as
      it is only on the thread that owns it, and nothing is copied there, so what it draws, logs or changes stays. On
      any other thread, one that C started or another one of the program's, each call gets a fresh context, built from
      the registered one as `context.for_thread` builds it, R-200, with the same effect tables and registries, and with
      a `temporary`, an `allocator`, random numbers and log lines of its own, whose memory ends with the call; the
      thread keeps only the emptied arenas for its next call, so a call every few milliseconds asks the system for
      nothing. So C may run one callback on several threads at once. `meta.callback` does so at each entry: it compares
      `context.thread` of the registered context with that of the context in the calling thread's slot, R-315, which is
      empty on a thread C started, installs that context or a fresh one, and on every way out puts back what the
      thread's slot, R-315, held before. A `@c_export` function called on a thread that has a context, R-315, runs with
      it. On a thread with none, one C started, it gets the program's foreign-thread template, which `main` or a
      `#program.Startup` function sets and a simulation replaces, carrying the effect tables, the `hash_key`, R-226, and
      `live`, R-432, of the context that set it and no other `with` replacement, R-200; the context is built once per
      thread, with the guard page and signal stack of R-316, and destroyed by a thread-exit destructor. C's calls are
      roots of the call graph, R-201.
- [ ] **R-303** `nya` writes no C ABI classifier. Every `@c_import`, `@c_export` and `c_fn` signature is lowered by
      asking the embedded clang: the build describes the program's C signatures and asks once, before code generation,
      for clang's function info for each C type, R-227, through `clang/CodeGen/CodeGenABITypes.h`, and copies each
      argument's and the result's decision, direct, extend, indirect, expand or coerced to a type, into the LLVM call,
      so a struct by value, a `u128` and a vector cross exactly as clang passes them on each target. Once LLVM's own ABI
      library covers every target of R-012 in the pinned release, the lowering moves to it, R-069. A variadic C call is
      allowed only to a function declared `variadic = true`, R-057, its arguments promoted as C promotes, `f32` to `f64`
      and integers narrower than `c_int` to `c_int`, a `c_float` as an `f32`; nya has no variadic functions of its own.
      A program's own C sources are data in the options `build.add_executable` takes, `.{ name, root, c_sources = .{
      "src/helpers.c" } }`, R-288. `f32x4` crosses as clang lowers `float __attribute__((vector_size(16)))`; `f16`
      crosses as `_Float16` only on targets where clang defines it, and elsewhere is an error, R-199; a struct aligned
      over 16 bytes passed by value is an error, since Win64 and SysV both pass it by reference but differ in who
      copies; a `@c_export` function may return a struct, declared in the header of R-227. By value cross the types C
      has: a number, a `c_longdouble`, a `b8`, an enum as its integer, a pointer, `?*T`, a `c_fn` and `?c_fn(...)`, a
      vector of numbers, a `distinct` type over one of them, and a `@c_layout` struct or a `@c_union` of such types and
      arrays of them. Any other type, a struct without `@c_layout`, a `String`, an array by itself, a `b1`, a tuple, a
      union or a function of nya, is an error at the parameter or result of the signature, or at the call through a
      `c_fn` of it, and passes behind a pointer. A `u128` parameter is ABI-safe only with clang-built C, since gcc
      passes `__int128` on the stack differently, and the `.ni` says so.
- [ ] **R-304** `nya bind` runs clang's preprocessor and record layout once per target of R-012 and writes one `.ni`
      when every target agrees, or `<stem>.ni` holding the binding most targets share and one `<stem>.<arch>-<os>.ni`
      for each target that differs, `sdl.x86_64-windows.ni` beside `sdl.ni`, the import `scope "sdl"` resolving to the
      file matching `build.target`, R-197, since `#ifdef _WIN32`, calling convention macros and bit-field layout differ.
      Field offsets, bit-fields and `@c_union` layouts are clang's for the target, never computed by nya. Every integer
      and floating type of C binds to a distinct type of `language/core`, beside `c_fn`, R-201: `char`, `signed char`
      and `unsigned char` to `c_char`, `c_schar` and `c_uchar`, `short`, `int`, `long` and `long long` to `c_short`,
      `c_int`, `c_long` and `c_longlong`, their unsigned twins to `c_ushort`, `c_uint`, `c_ulong` and `c_ulonglong`,
      `float` and `double` to `c_float` and `c_double`, and `long double` to `c_longdouble`. Their width, alignment and
      signedness are the target's, one row of one table for each target, which a test holds to clang: `c_long` is 32-bit
      on Windows and where a pointer is, `c_char` is unsigned on `aarch64` and `riscv64` Linux and Android and on the
      `none` targets of `aarch64`, `riscv64` and `riscv32`, never a fixed `s64` or `u8`. Each but `c_longdouble` is `pub
      distinct` over the nya number it is there, R-044, so it takes a literal and converts by name. `long double` has 80
      bits on `x86_64` but for Android, 64 on `aarch64` Windows and 128 elsewhere, formats nya has no number for, R-030,
      so `c_longdouble` is a type of C's size and alignment that crosses to C and back by value, R-303, lies in a
      `@c_layout` struct, a `@c_union` and an array, and is zero by `meta.zero`, R-117. It has no operator, no literal
      and no conversion, each an error, on every target alike. An enum's names stay whole, `.SDL_GPU_FILLMODE_FILL`,
      never cut by a common prefix, so C's documentation and a search find them; one that is a word of nya's or
      `from_value`, R-037, gets a trailing `_`, and one that is then taken gets another. A variadic function binds with
      `variadic = true`, R-057; one that takes a `va_list`, and a parameter or a field that points to a variadic
      function, is skipped with the `warning` below. Where C gives one value of an enum a second name, the enum keeps
      the first in C's order, and the other stands behind it as a constant, `pub const Kind.OTHER: Kind = .FIRST;`:
      `.OTHER` is a value wherever a `Kind` is expected, and as a `case` of a `switch` an error that names `.FIRST`,
      since the two are one arm. An object-like macro binds as a constant when clang evaluates it; a function-like macro
      is not bound, and the binder reports each one it skipped as a `warning` diagnostic on standard error, R-336. Each
      field of a struct it writes has its zero as its default, so `.{ target_unit_meters = 1.0 }` builds a struct of
      sixty fields as C's designated initializers do, and `.{}` is C's `= {0}`, R-117. The default is a literal: `0` for
      an integer or a bit-field, `0.0`, `false`, `.none` for an optional pointer, the name an enum gives zero, and `.{}`
      for a struct and for an array of any length, R-280. A field whose zero has no such literal has no default, so a
      literal names it, R-049: a `@c_union`, an enum that names no zero, a `c_longdouble`, and a struct or an array that
      holds one of these; `meta.zero(T)` gives such a struct whole, R-117. The fields of a `@c_union` have no defaults.

      The files are written under `vendor/`, R-227, named by the header's file stem in lowercase, R-306, so `SDL.h`
      gives `vendor/sdl.ni`. `nya bind my-lib.h -name my_lib` gives `vendor/my_lib.ni`, since a stem with a `-` or a
      `.` is no scope's name. A `<...>` include resolves against the header's include root, the nearest directory
      above it named `include` or else its own directory, before the C headers `nya` ships for the target, R-013. A
      `.ni` holds the declarations of the bound header and of every header under its include root that it includes,
      directly or through another, so `SDL.h`'s binding holds all of SDL; a declaration of a header outside that root,
      the C headers `nya` ships among them, is bound only where a bound declaration reaches it, a record reached only
      through a pointer as an opaque type.
      One C form has one nya form, and nothing is left out in silence: each declaration without a form is a `warning` at
      its name saying why, and so is what a bound one loses: `volatile`, a function declared without its parameters,
      `int f();`, an alignment below its type's, a name nya cannot spell. Only an object-like macro clang evaluates to
      no constant is left to `-compiler_dump bind`. A target the header does not compile for has no interface and is a
      `warning` naming it and clang's first error; the bind fails with clang's errors where no target compiles.
      Names are upstream's whole, `SDL_CreateWindow`, `SDL_GPU_SHADERSTAGE_VERTEX`, with a `_` behind a reserved word, a
      name nya gives a type, `s64_`, or one of the prelude, `Range_`, R-258, but a typedef that means the same type is
      that type; a tag whose name C also gives something else takes its keyword in front, `struct_stat`. A name that is
      still taken gets one more `_`, settled before anything is written, so every reference means the declaration it
      names, and is a `warning` at the C name it no longer has. The library of each `@c_import` is the header's stem.
      A pointer is `?*mut T`, and `?*T` to `const`, since C never says whether it may be null, R-254. `void *` is `?*mut
      u8`, `const void *` is `?*u8`, and `char *`, `unsigned char *` and an array of either are bytes in the same way,
      `?*mut u8` and `u8[16]`, as a string literal is, R-106; a `char` by itself is a `c_char`. A list is what C
      declares, a pointer beside its count, `data: ?*mut ?*mut ufbx_node; count: u64;`, never a `Slice`, since no header
      says which field counts which. A function pointer is `?c_fn(fn(...) -> R)`. `int32_t`, `uint8_t`, `size_t` and the
      C library's other fixed typedefs are the nya type of that width, and so is a header's own typedef named as the nya
      number it is on every target, `typedef unsigned char u8;`. The lanes of a vector are nya numbers too, `f32x4`. Any
      other typedef the header declares is an alias, `pub const SDL_WindowFlags := Uint64;`. An enum is open over
      clang's integer type, R-037, `enum open u32 { ... }`, or the matching signed one, `u8` for C's `_Bool`, each value
      written out. The names of an enum without one are constants, and an enum only declared is `@opaque`. One that
      names a value of more than 64 bits is left out with a `warning`, as such a macro is. A struct is `@c_layout`,
      `@align(n)` before it where C aligns it whole and before a field C aligns by itself, by an attribute or a
      typedef's, a union is `@c_union`, and a type without a body is `@opaque`. An anonymous member is a field
      `anonymous_<position>` marked `@c_promoted`, and its type, like that of a member of an unnamed type, is named
      after its owner and field, `ufbx_vec3_anonymous_0`; its own name and those of all members found through it, at any
      depth, are distinct. `bits(n)` is C's `unsigned int` bit-field of `n` bits. A struct whose fields these rules
      would not put where clang does, packed or with a bit-field of another type or aligned below its type, keeps its
      size and alignment as one field, `bytes: u8[size]`, and an array without a length is left out, each with a
      `warning`. A function that takes or gives such bytes by value is left out too, since C passes a struct by what its
      fields are, R-303. So is one that takes or gives by value what C passes otherwise than a struct of the same
      offsets: a struct that is `packed` or has an array without elements or an unnamed bit-field, a
      `transparent_union`, and whatever holds one of these. A function that takes a pointer to any of them is bound. A
      pointer to data aligned below its type has no form. An object-like macro is a constant, whose casts and other
      macros' names are clang's to evaluate, so `CURL_SOCKET_BAD` binds as `-1`. One that expands to number literals and
      operators alone, `0x20u` or `(1u << 1)`, is a number and no declaration with a C type, so it binds untyped, R-261,
      `pub const SDL_INIT_VIDEO := 32;`, and takes the type of its place: `SDL_Init(SDL_INIT_VIDEO)` checks as it stands
      in C, for a parameter of `Uint32` and of `unsigned int` alike. Its value is the one C computes, `(~0u)` being
      `4294967295` and `0.1f` the `f64` equal to it, `0.10000000149011612`. Where nothing gives a type, as for an
      argument of a variadic function, it has R-261's default and not that of its C suffix, so such a call names a wider
      one, `c_longlong.(FILE_SIZE)`. Any other has the type C gives it: one with a cast, a call or the name of a
      declaration, `((Uint32)1)` being a `Uint32`, and a `sizeof`, whose `size_t` is a `u64`. One written through
      `INT64_C` or `UINT64_C` is `s64` or `u64` on every target, and a string a `*u8`. A macro that expands
      to `__LINE__`, `__FILE__` or another value of the place it is used at is no constant. One whose value has no
      literal, a pointer, a `long double`, an infinity, a wide string or 128 bits, is left out with a `warning`, and so
      is one that takes more than 65,536 tokens to expand, or as many bytes of text that `#` and `##` spell, counted as
      they are made, those of each step and each argument among them, or that nests calls more than 1,000 deep. All
      macros of a header together have 4,194,304 tokens and 67,108,864 bytes of text, which those its own lines use take
      first and then each constant in the order clang holds them, a file's own before those of the files it includes: a
      header whose own lines pass either, or nest calls deeper, or spell more than 65,536 bytes with one `#` or `##`, is
      an error there, and one whose constants do loses the last ones of that order. An `extern const` variable is an
      `@c_import` of its type; a variable C may write is left out with a `warning`. A function whose body the header
      holds, `static inline`, is in no library, so the bind writes `<stem>.inline.c` beside the `.ni`, one definition
      for each, `nya_inline_<name>`, that calls it, never a macro of its name, and the `.ni` imports that symbol under
      the function's own name. The library's build compiles the file with its own sources, as the shipped libraries'
      does, R-404. An inline function that is variadic, or that takes or gives a type no second declaration can write, a
      struct without a name or one its parameters declare, or whose call C refuses, since it is `unavailable`, or is
      inlined or takes a vector for a processor the target is not, is left out with a `warning`. So is what no import
      names or reaches: a symbol R-057 refuses, C's `main` among them, a `static` function without a body, an `extern
      const` variable each thread has its own of, a name that is `_` alone, and every `overloadable` function but the
      first of its name, which is imported by its mangled symbol. A `void` function C marks as never returning gives
      `noreturn`, R-060, and any other one its own type and a `warning`.

### Library configuration and privacy

A library is configured by the parameters of its scope line, which are data, never code removal. Privacy beyond `pub` is
a library check.

```nya
// lib/ring.nl
scope ring(slots: u64 = 8) requires slots > 0;

@opaque
pub const Ring := struct { samples: f32[slots]; };

// an importer
const ring := scope "lib/ring"(.{ slots = 1024 });
```

- [ ] **R-229** A library's build time configuration is its file scope's parameters, R-238: `scope ring(slots: u64 =
      8);` on the first line of `lib/ring`, set by the importer, `const ring := scope "lib/ring"(.{ slots = 1024 });`,
      with the defaults where nobody sets them. The values are data, never code removal, R-197: an array's size, a
      ceiling, a feature that a function checks with `if`, and the linker drops what that `if` makes unreachable. What a
      program learns only when it runs is no such parameter: `std/job` takes the number of its workers when a pool is
      made, `job.Pool.create(.{ workers = 32 })`, so one import serves pools of every size. Two imports with different
      arguments are two instances, and an engine singleton that must be one says so with `@single` on the line after its
      scope line, R-238, which makes a second set of arguments an error naming both imports. Of two `@single` instances
      the error stands at the later import in a depth-first walk from the root in import line order, the earlier a
      secondary span. A program writes as many sets of arguments as it likes. An import that stands again in what it
      gives, each time under other arguments, `scope ring(n: u64); const s := scope "ring"(.{ n = n + 1 });`, has to
      come back to equal ones within 256 scopes, and is an error at the import otherwise, as R-311 ends instances, in
      whatever order the imports stand, which names the bound that was met. What one written import leads to counts
      together, whichever imports repeat on the way, for each file apart, so a recursion through two files may take 256
      scopes of each. A recursion over arguments may otherwise be as deep as its scopes are many. One more bound holds
      where the type or the default of a parameter reads earlier parameters: it is read under the arguments known by
      then, and what an import leads to from there is no set that a program wrote. All those scopes of a program
      together end at 65,536, and once there are 1,024 of them, a way of more than 256 steps through any files, those a
      program wrote included, leaves all other imports together 512 repeating scopes for each file of the program.
      Imports that repeat together without an end are one error, at one of them. An argument, a default or a clause that
      needs what the import itself gives is a circle, R-198. That of a clause is one also where its values would end,
      since the import gives nothing before its clause holds.
- [ ] **R-228** A library check, `std/check`, not the language: a module whose path has a segment `internal` is
      importable only from modules under the directory that holds that segment, as in Go, so a package keeps helpers
      private without a second visibility keyword. That it needs nothing more is the acceptance test of R-246 and R-248.

## Compile time

### Evaluation

Every `const` is compile time code, run by the interpreter over the same typed program the backends read, so a function
has one meaning in both places. Compile time code is pure, as `#pure` means, and reproducible: no clock, no entropy, no
effects but `Builder` requests. Types are ordinary values there, and an `unroll for` over a known sequence unrolls.

```nya
const SINE_TABLE := sine_table_make(256);

const sine_table_make := fn($count: u64) -> f32[count] {
    let mut table := f32[count].{};
    for index in 0 .. count {
        table[index] = math.sin(math.tau * convert.exact(f32, index) / convert.exact(f32, count));
    }
    return table;
};

const Bullets := meta.soa(Bullet);
```

- [ ] **R-070** Every `const` declaration is evaluated at compile time. No `#run` exists. Compile time code allocates in
      `meta.arena()`, `meta.arena().copy(values)` copying a slice there, and what a constant's value points into there
      becomes part of the constant in the executable's read-only data, interned by the rules of R-290.
- [ ] **R-071** Types are values of type `type` at compile time. A parameterised `struct`, `union` or `distinct` is a
      generic type, R-051, and a function returning `type` computes one from compile time code, `meta.soa(Particle)`. A
      parameterised `struct`, `union` or `distinct` is keyed by its declaration and all its arguments, phantoms
      included, R-048, R-311. A type a function body builds as a value of type `type`, `return struct { ... };` or
      `meta.struct_make` in that body, is keyed by that expression's stable key plus the canonical encoding, R-289, of
      the compile time values it captures, never by the call that produced it, as Zig's since 0.12, so such an
      expression that captures nothing gives one type whatever the function's arguments. A function argument's identity
      is its stable symbol, R-025, and a function literal's the call and the constant that hold it, R-065, plus the
      canonical encoding of its captures. Memoization is an optimization the language never observes: memo on, off or
      evicted, a program gets the same types, constants and diagnostics. A type constructor's parameters take only
      keyable values, and instantiation nests to a bound, R-311.
- [ ] **R-074** A compile time function derives values, types, generic instances and constructed scopes, R-243. It never
      inserts source text, never adds a declaration to a scope, never rewrites a declaration someone wrote, and never
      changes the meaning of one: whatever it returns, its caller binds with `const`.
- [ ] **R-075** An `unroll for` over a sequence known at compile time, such as `meta.fields(T)`, `meta.tagged(T)` or a
      variadic tuple, compiles its body once per element, so each element keeps its own type, R-275. The form marks it,
      never the sequence: a plain `for` over a constant stays a run time loop. Each copy is a labelled block, R-284, so
      `continue` leaves the copy and `break` leaves them all, and an `if let` over a compile time `.none` drops its arm
      unchecked, so a copy for a field without the tag never meets the code that needs it.
- [ ] **R-077** Any function runs at compile time unless it reaches a `@c_import`, a GPU builtin, a pointer made from an
      integer, an `asm` block, R-180, `std/mmio`, R-181, an intrinsic the interpreter does not implement, R-247, or a
      platform module, R-130, except `file.embed`, R-105, the one `std/file` function compile time code may reach.
      Reaching one is an error at the compile time call, naming the call path. A device address is reached only through
      `std/mmio`'s `mmio.at(T: type, address: u64) -> mmio.Register(T)`, read by `mmio.load(register) -> T` and written
      by `mmio.store(register, value)`, R-181, which lower to the `volatile.load` and `volatile.store` intrinsics, so
      each of them reached at compile time is that error at the call.
- [ ] **R-078** Compile time code has no effects. It reads files only through `file.embed`, R-105, and `build.nl` writes
      files or starts processes only by adding requests to the `Builder`, from `main` or a message handler, R-260,
      which `nya build` carries out after `main` returns, in order.
- [ ] **R-079** Compile time code has no clock and no entropy. `build.metadata` holds `timestamp: time.Instant`, R-372,
      from `SOURCE_DATE_EPOCH`, and `seed: u64`, derived from the build, so a build reproduces bit for bit.
      `context.entropy.fill(bytes: Slice(*mut u8))`, getrandom's shape, reached at compile time is an error at the call,
      R-077, as a clock read is.
- [ ] **R-080** Compile time execution has the target's sizes, layouts and float semantics, not the host's, its float
      math from `std/math`, never the host's `libm`, R-042, and two budgets per top level evaluation, fixed at 10^9
      steps and 1 GB of memory. A step is one instruction, and an instruction that writes memory counts one more for
      each 64 bytes it writes, so a copy of 100 MB costs what it takes. The evaluations that run at one time in one
      process share 1 GB in all: one that meets that limit while others run gives its memory back and starts again once
      it runs alone, so it waits and fails only where it would alone. Exceeding either is an error with the call stack.
      Every memoized result stores the steps and bytes its first evaluation charged, and a hit, in memory, from the
      cache of R-017 or in a journal replay, R-260, charges them again, so a budget depends only on the program, never
      on what is cached: a constant fails at the same point cold, warm and in `nya lsp`. A constant is a top level
      evaluation of its own: one that reads it is charged its value's bytes and none of its steps.
- [ ] **R-081** The language server evaluates compile time code exactly as `nya build` does and never carries out
      `Builder` requests, so a constant has the same value in the editor and in the build. It never clones or fetches,
      so opening a file pulls no code from the network and never prompts for credentials: a repository missing under
      `vendor/` is a diagnostic at the import offering `nya build`, R-286. Opening a checkout runs none of its code
      natively: in a project the user has not trusted every macro but the toolchain's own runs in the interpreter, under
      the budget of R-080 and with the same result, R-274. The editor states the trust, as the initialization option
      `trusted` of `nya lsp`, by the project's path in the user's own settings, and no file of the project can state it.
      In a trusted project native macros, R-274, run in one child process, `nya` started as a macro host, restarted
      after a crash, which becomes a diagnostic at the macro's use; `nya build` may run them in its own process. A
      generated test holds the property: for each seed, the diagnostics and checked types of every declaration from `nya
      check` equal those the server reports after replaying a seeded edit sequence, but for what only the lowering
      refuses, `N0026`, a `not supported yet` it gives and a body's `let x := 1e-9;`, which shows in `nya check` alone,
      since `nya lsp` lowers nothing, R-381. The server takes what it must know of a project, its target, grants,
      options and the formatter's two settings, from the project's build program, R-440, and from no other file: the one
      of the nearest `build.nl` above the file, or the default one. It runs that program's `main` as `nya check` without
      a word does, `builder.command` being `.check` and `builder.words` empty, so the editor and that command agree.
      Opening a file so runs code that can do nothing to the machine: `main` runs in the interpreter without effects,
      R-078, under the budget of R-080, its requests are never carried out, nothing is fetched, and a vendored package's
      `build.nl` never runs, R-307. A build program with an error gives its diagnostics, and the server goes on with the
      settings of its last run without one, else with the default program's. The server checks one active target, the
      one the build program states, else the host's. `nya check` checks that one too, and beside it each pair of
      `build.check(builder, .{ targets })`, `build.TARGETS` being every pair of R-012, as a full build would; `-target
      <pair>` checks that pair alone. Of the pairs a program states it skips `none` where no executable has a `layout`,
      R-181, R-288, printing each skipped pair and why. Compile time code, interpreted or native, polls salsa's
      cancellation every 4096 steps, so a heavy constant never blocks the next request, and a cancelled result is never
      memoized.
- [ ] **R-289** Compile time values have one canonical encoding: a scalar by its bits, every NaN as the canonical quiet
      NaN, R-042, so `-0.0` and `0.0` are different arguments and every NaN is one; a pointer followed, its allocations
      renumbered in depth-first order, so two equal value graphs encode equally whatever their allocation ids; padding
      left out; a `type`, scope or `meta.Code` by the stable key of what it names, an anonymous struct by its key of
      R-311. Memo keys, type identity, R-071, the compile time cache of R-017 and instance symbols, R-025, use it and
      nothing else, never raw bytes. That a call is memoized changes no result, which the `memo_identity` fuzz target
      holds; no counter does. A closure literal as a `$` argument is the call and the constant that hold it, as R-065
      names it, plus the encoding of its captures, so moving the literal in its file changes no symbol. An encoding
      above 64 bytes enters a stable symbol as its hash, and the debugger prints the arguments from a side table.
- [ ] **R-290** Interning a constant's final value walks it once. A `*mut` reachable from it is an error naming the
      field path; a `type`, scope or `meta.Code` handle reachable from anything a run time function reads is an error
      naming the field, while compile time code may read it, run time reflection reading `meta.type_info`'s generated
      table instead, and the entry `meta.value_broken` answers with holding its text and span alone, R-240; a pointer
      into a freed or foreign allocation is an error; padding is written as zero. Pointers into the arena compare and
      order only within one allocation: comparing or ordering pointers into different allocations, or turning one into
      an integer, is a compile time error, as in Rust's constant evaluation, so two constants with equal bytes have
      unordered pointers at compile time and may share one address at run time. A function value in a constant is stored
      as its stable symbol, R-025, and lowered per mode: a slot index where calls go through the table of R-019, an
      address elsewhere, and a `c_fn`, R-201, under ORC the fixed address of a per-slot trampoline that jumps through
      the slot, stable across patches.

### Compile time parameters and requirements

A generic function states what it needs in `requires`, and the checker holds both sides to it: the body once against
what the shapes grant, each call by membership. Compile time entries fail at the call that breaks them. Instances share
a body wherever their layouts and everything the body resolved through them agree.

```nya
const maximum := fn(values: Slice(*$T)) -> ?T
requires T: Ordered
{
    if values.count == 0 {
        return .none;
    }
    let mut best := values[0];
    for value in values {
        if value > best {
            best = value;
        }
    }
    return best;
};
```

- [ ] **R-082** A `requires` clause that reads only compile time parameters is checked at compile time at each call. Its
      failure is an error at the call naming the clause, so a generic function states what it needs of its types. An
      entry may be `meta.require(condition: b8, help: String, edit: ?meta.Edit = .none)`, R-247, whose help and
      `certain` edit, R-141, the failure prints, so a `std` operator states its own fix: `Option.or` requires
      `meta.require(T != noreturn, ...)`, and `String`'s integer `(_[_])` is an overload whose entry is always false.
- [ ] **R-084** A parameter states only its type, `T: type` or a binding `$T` inside a parameter's type, and `requires`
      lists what must hold of the parameters, R-240: shapes, a type meeting several joined by `+`, `T: Ordered +
      Hashable`, R-223, and predicates over values, `count > 0 and count <= capacity`, R-154, the entries joined by
      `and`. The clause is one boolean expression, and a membership test `T: S` is a boolean in it like any other, true
      when `T` meets the shape, so `not`, `and`, `or` and parentheses combine it: `not T: Formattable`, and `(T: Numeric
      or T == b8)`, two alternatives, the `or` in parentheses as R-240 has it. `S` is any compile time expression naming
      a shape; it ends at an `and` or an `or`, so one that holds either stands in parentheses. A shape of another scope
      is read through that scope's binding, `requires M: types.Functor`, R-238. Every entry must hold, and a failed
      check names the entry. A binding `$T` stands inside a parameter's type, or in the result type when no parameter
      binds it; then the expected type at the call binds it, and a call with none is an error naming `T`. A `T: type`
      parameter is always a compile time parameter: a call names an instance, and a compile time call memoizes per
      instance, R-289. A call binds its parameters from the arguments that are not untyped literals, left to right, a
      postponed function literal once the earlier arguments leave it one type, R-313, then from the expected type, then
      types its untyped literals against the bound parameters, defaulting what stays unbound, R-261. A postponed literal
      whose parameter types still hold a variable after the typed arguments and the expected type waits until the
      untyped literals bind or default it. A body is checked once at its definition against what its shapes grant, those
      of the tests joined by `and` at the top of the clause, since one under `not` or `or` does not hold for every
      instance and grants nothing. A function over an instance of a generic whose declaration carries `requires`, a
      `distinct` among them, assumes those entries, so `Total.combine` over `Total := distinct(T: type) T requires T:
      Addable` adds without restating them, and a call is checked by membership alone, an error naming the shape and the
      missing field or function. A body that walks a type's fields, `unroll for field in meta.fields(T)`, is checked
      again for each instance, and its errors name the instance; such an error stands at the code in the body that
      fails, naming the instance, and only a failed `requires` entry stands at the call, R-143. Resolution in a body
      checked at its definition is final: in a body generic over `T: Formattable`, `print(value)` resolves once to the
      generic `print`, never per instance to a concrete `print(u8)` when `T` is `u8`. Only the copies of an `unroll for`
      body and the arms of a compile time branch over `T` resolve per instance. A body whose parameters carry no shapes
      is checked per instance, `body_check(instance)`, and once at the definition for what needs no `T`: names, arity,
      literal types; parameters whose only shape tests stand under `not` or `or` carry none in this sense. With shapes
      the definition check is the whole check, but for those copies and arms, and instances only lay out. `type` grants
      copying, `size_of` and passing on, for every type but a `@link_sized` one, which has no size, R-041.
- [ ] **R-085** A generic function is instantiated once per distinct layout, not per distinct type: instances whose
      compile time arguments differ only in phantom parameters, R-048, or in types of the same layout share one body,
      but only when they also agree in every attached function, operator and default the checked body resolved through
      `T` and in every reflection read of `T`, `meta.type_info(T).name` included, never by layout alone: two distinct
      types of one layout that attach different `hash` functions get two instances. The speed benchmarks count instances
      from P4 on, and `nya query instances [symbol]`, R-340, counts the shared bodies: one `instances` event per generic
      function, `{symbol, instances, bodies}`, sorted by symbol, R-336, and one line per function in `human`.
- [ ] **R-310** `language/core` declares two shapes, R-223: `IntegerLiteral`, requiring
      `from_integer_literal: fn(value: meta.Integer) -> Result(Self, literal.Error)`, and `FloatLiteral`, requiring
      `from_float_literal: fn(value: meta.Number) -> Result(Self, literal.Error)`. Their values are exact, R-262, so a
      BigInt takes any integer and a decimal type takes `0.1` exactly, and `literal.Error` is
      `.out_of_range(.{ minimum, maximum })`, `.inexact(.{ nearest })` or `.message(text)`. `meta.Integer` is an
      unbounded integer and `meta.Number` an exact rational, both compile time only, with `fits(T)`, `as(T) -> ?T`,
      exact or `.none`, and `scaled(T, base, exponent) -> ?T`, the value times `base` to the `exponent` as `T` when
      exact and in range, so a Q16.16 reads `value.scaled(s32, 2, 16)`. `language/core` attaches both to every integer
      and float type, `f16` and its vectors included, R-199, as language items with native implementations, R-401,
      `FloatLiteral` to an integer type taking only
      integral values. `Integer` includes `IntegerLiteral`, and `Float` both. An untyped literal takes a type `T`
      exactly when `T` meets the matching shape. The conversion runs at compile time once per type and value, memoized,
      and its result is a constant, R-070; an `.error` is a compile error at the literal naming the type's reason, its
      range for `.out_of_range` and the nearest value for `.inexact`. In a body generic over `T`, `total + 1` checks
      once at the definition under `requires T: IntegerLiteral` or a shape including it, and fails there under a shape
      without it. The conversion runs per instance, `300` into `T = u8` failing with the instance chain, R-311. A
      distinct type takes both shapes from its base, R-033, a predicated one included, whose clause is then checked on
      the converted value per instance, R-154. So a fixed point type such as Q16.16 is a struct attaching both, never a
      distinct of its raw integer, which would read `1` as the bit pattern `1`.
- [ ] **R-311** A type constructor's compile time parameters take only keyable values: integers, `b8`, `char`, enums,
      `type`, `scope`, a function by its declaration and instance, `String` and slices of keyable values by content, and
      structs, tuples and arrays of keyable values part by part, a float by its bits after NaN canonicalization, R-289,
      so `Filter(0.0)` and `Filter(-0.0)` are two types and `Filter` of two NaNs one. A raw pointer or a `meta.Any` as
      such a parameter's type is an error at the parameter's declaration, since an address in `meta.arena()` follows
      allocation order and would change a type's identity with edits elsewhere. A parameter of a function type takes a
      declared function alone, and a closure given for it is an error at the argument, since a closure's type is written
      as a function's is. An interned type is keyed by its declaration's stable symbol, R-025, and the canonical
      encoding of its arguments, R-289, never by interning order; a type a function body builds has the key of R-071; an
      anonymous struct, R-213, has no declaration and is keyed by its fields in order, each by its name, its type's key,
      its marks and tags in the order reflection lists them, the text of its `///` lines and its default, a tag's value,
      a mark's argument and a default, each a compile time constant, R-326, by its canonical encoding, R-289, never by
      the place that writes it, so a type is the same after a declaration shuffle, an incremental edit elsewhere and a
      hot reload, and cached artifacts, R-017, key on it. Instantiation nests at most 64 deep, and a type constructor
      raises its own bound with `limit depth N`, R-067. How deep an instance nests is read from its own arguments: how
      many types stand in one another there, whatever led to it. In a type that a declaration writes only the instances
      of type constructors count, since nothing asks for what stands behind a pointer. In the arguments of a function,
      and of an entry of a clause, R-084, a pointer, an array, a tuple and `?` each count too, so they may nest as deep
      as the deepest a constructor of the program allows and as much again, 128 where none raises its bound: a function
      takes whatever a constructor allows, and what others put around it. An instance past its bound is an error, at the
      call that grows the argument, or at the last call where none does, and nothing checks or runs it. A row of calls
      over arguments that stay is as long as it likes, and one function has as many instances as the program asks for.
      What multiplies has a bound as well: where a call's arguments are written over the arguments of the instance it
      stands in, the call grows them, and the instances of functions, or the entries of clauses, that one instance leads
      to by such calls alone are over at most 4,096 lists of arguments. Calls with arguments of their own add up and
      count for nothing, also where such a type is by chance one of the instance's arguments, `take(held)` after `let
      held: ?*u8 = .none` in an instance over `u8`, and so whether a program is accepted never depends on the order of
      its declarations. Each cause is one error, functions that call one another without end being one, beside every
      other error of the program, R-142, and a type nested too deep that functions pass on behind a pointer is the error
      of the function that R-330 names. A type constructor whose members, by value or behind a pointer, hold it over an
      argument written over its own parameter never ends, so it is an error at the member that grows it, used or not,
      the first to be named where several grow one another: `const Nested := struct(T: type) { inner: ?*Nested(T[2]);
      };` fails with an error naming 64 and the growing argument, and `struct(T: type) { left: Nest(?T); right:
      Nest(*T); }` is this error and no cycle of R-198, as no two of its instances are one. An error found inside an
      instance names the 4 innermost instantiations of the chain that reached it and the outermost one.
- [ ] **R-083** A struct of function literals passed as a `$` parameter is a compile time table. A type constructor that
      takes one builds a type around it, as an OCaml functor builds a module from a module, so a container takes its
      hashing or ordering as a table and two tables give two types. Tables build types and stop there: the structures
      over a constructor, `Functor` to `Traversable`, are constructor shapes met by plain attachments, R-373, R-375,
      never a table such as `Option.monad`.
- [ ] **R-375** A library, `std/types`, not the language: the structures of category theory as shapes, R-223, R-373, in
      the table below. Each requires one operation per role, never two defaulting each other, and defaults each name in
      one shape only, so a type attaching `pure` and `bind` meets `Monad`, takes `map`, `zip` and `join` from it and so
      meets `Applicative` and `Functor`, while its own attachment wins, as an error-collecting `zip` does. A shape
      includes the one it extends, `const Monoid := struct {} requires Self: Semigroup;`, R-223, so no requirement is
      restated, and `Traversable.traverse` carries its `requires F: Applicative`, R-256. Functions pass as `$`
      parameters, instantiated once per literal, R-053, so `maybe.map(fn(x) x + 1)` compiles, once inlined, to the
      `switch` it replaces. `Applicative` is the monoidal form, `pure` and `zip`, since nya does not curry: `<*>` is
      `zip`, `*>` and `<*` keep one side, `types.zip_with(first, second, $combine)` combines two and
      `types.zip_all(.{ a, b, c }, $make)` any number over R-209's `..$Values`, so five checks build one struct without
      nesting tuples. The structures are for data, values absent, failed, many or partial; effects stay context fields,
      R-200, so `std` ships no monad transformers and no free monads, and `!` and `?`, R-036, are the do-notation of the
      short-circuiting ones, a `chain { }` block deferred. A second instance is a distinct type declared `pub distinct`,
      R-033, R-044, so a program converts into it: `Sum(T)`, `Product(T)`, `Minimum(T)`, `Maximum(T)`, `First(T)`,
      `Last(T)`, `All` and `Any`, so `types.fold_monoid(scores |> iter.map(types.Sum(u32).(_)))` sums. `Sum(T)` and
      `Product(T)`, `requires T: Integer`, combine with wrapping `+%` and `*%`, so they are lawful, and `CheckedSum(T)`
      and `CheckedProduct(T)` trap on overflow, R-032, lawful only where nothing overflows. A struct or tuple of members
      is a `Semigroup` and a `Monoid` part by part, R-237. `iter.parallel_fold` requires `Monoid`, its unordered form
      `CommutativeMonoid`, and `iter.parallel_fold_into(items, $step: fn(total: *mut M, item: *A), memory, options)`
      folds each worker's piece into one `M` in place and uses `combine` only to merge the pieces, returning
      `Result(M, error.Error)`, failing when a worker's arena is full or a thread does not start, so a container monoid
      allocates per worker, never per item, as Rayon's fold then reduce. `types.traverse`, `fold_derive` and
      `parse.many` trap with `out_of_memory` when their arena is full, R-216. A `Slice` is no `Functor`, since mapping
      one allocates and `$A` would bind its pointer type, and neither is an iterator, whose type is its adapter chain:
      an iterator maps with `iter.map` and folds as a `Foldable` through its `Item`, R-217, and `T[N]` maps by value.
      `$A` binds a constructor's first parameter, R-374, so `Either` maps `left` and `Function(_, B)` contramaps its
      input, a `Contravariant`, the reverse of Haskell's and Scala's, which the `std/types` guide says first. A natural
      transformation is a generic function, `fn(value: $F($A)) -> G(A)`, passed on only as a `$` argument, R-373. Each
      operator is a default beside the named function, which stays the primary form, as `|>` stays, and joins a group
      `std/types` places, R-269: `combine` (`<>`, right) below `add` and above `shift`; then below `annotation` and
      above `pipe`, tightest first, `apply` (`<$>`, `<*>`, `*>`, `<*`), `alternative` (`<|>`) and `bind` (`>>-`, since
      `>>=` is R-116's shift and assign), with `compose` (`>=>`, `>>>`, `<<<`, right) unrelated to those three, so
      mixing them needs parentheses. `>=>` is a free operator under `requires M: Monad`, since both its operands are
      functions, R-192. The laws are tested, R-376.

| shape                  | `Self`         | requires                                                                                                                                            | defaults                                                        | in `std`                                                                      | laws                                                                    |
| :--------------------- | :------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------- | :---------------------------------------------------------------------------- | :---------------------------------------------------------------------- |
| `Semigroup`            | a type         | `combine(left: Self, right: Self) -> Self`                                                                                                          | `<>`                                                            | `Sum` to `Any`, `CheckedSum`, `CheckedProduct`, `Comparison`, `?T` of a `Semigroup` `T`, structs and tuples of members | associativity                                                           |
| `Monoid`               | a type         | includes `Semigroup`; `empty() -> Self`                                                                                                             |                                                                 | as `Semigroup`, but `First` and `Last`, whose optionals are monoids           | left and right identity                                                 |
| `CommutativeMonoid`    | a type         | includes `Monoid`; `commutative`, its `combine` again: `const Sum.commutative := Sum.combine;`                                                      |                                                                 | `Sum`, `Product`, `Minimum`, `Maximum`, `All`, `Any`, `CheckedSum`, `CheckedProduct` | commutativity                                                           |
| `Functor`              | `Self($A)`     | `map(value: Self($A), $transform: fn(item: A) -> $B) -> Self(B)`                                                                                    | `<$>`, transform first                                          | `Option`, `Result(_, E)`, `Either(_, R)`, `Identity`, `T[N]`, `Store(_, S)`   | identity, composition                                                   |
| `Contravariant`        | `Self($A)`     | `contramap(value: Self($A), $transform: fn(item: $B) -> A) -> Self(B)`                                                                              |                                                                 | `Predicate`, `Comparison`, `Function(_, B)`                                   | identity, composition                                                   |
| `Bifunctor`            | `Self($A, $B)` | `map_both(value: Self($A, $B), $first: fn(item: A) -> $C, $second: fn(item: B) -> $D) -> Self(C, D)`                                                |                                                                 | `Result` with `map_error`, `Either` with `map_right`                          | identity, composition, agreement with the halves                        |
| `Profunctor`           | `Self($A, $B)` | `map_ends(value: Self($A, $B), $before: fn(item: $C) -> A, $after: fn(item: B) -> $D) -> Self(C, D)`                                                |                                                                 | `Function`, `Kleisli(M, _, _)`                                                | identity, composition                                                   |
| `Applicative`          | `Self($A)`     | includes `Functor`; `pure(item: $A) -> Self(A)`, `zip(first: Self($A), second: Self($B)) -> Self((A, B))`                                           | `<*>` for `zip`, `*>`, `<*`, `zip_with`, `zip_all`              | as `Functor`, but `Store`                                                     | `zip` associative with unit `pure(.{})` up to R-377's isos, naturality  |
| `Alternative`          | `Self($A)`     | includes `Applicative`; `fail(A: type) -> Self(A)`, `choice(first: Self($A), second: Self(A)) -> Self(A)`                                           | `<\|>`                                                          | `Option`, `std/parse`'s parsers                                               | `fail` the identity of `choice`, associativity                          |
| `Monad`                | `Self($A)`     | `pure`, `bind(value: Self($A), $next: fn(item: A) -> Self($B)) -> Self(B)`                                                                          | `map`, `zip`, `join`, `>>-`                                     | `Option`, `Result(_, E)`, `Either(_, R)`, `Identity`                          | left and right identity, associativity                                  |
| `Comonad`              | `Self($A)`     | includes `Functor`; `extract(value: *Self($A)) -> A`, `extend(value: *Self($A), $transform: fn(focus: *Self(A)) -> $B) -> Self(B)`                  | `duplicate`                                                     | `Identity`, `Store(_, S)`, a stencil built while compiling being `Store(Cell, Index)` | `extend(extract)` the identity, `extract` after `extend`, associativity |
| `Foldable`             | a type         | `walk`, R-059, and `Item: type`, R-217                                                                                                              | `types.fold(items, initial, $step)`, `types.fold_monoid(items)` | all `for` walks, iterators; no tuple, `Result` or `Either`                    | `fold_monoid` the fold of `combine` from `empty`                        |
| `Traversable`          | `Self($A)`     | includes `Functor`; `traverse(items: Self($A), $transform: fn(item: *A) -> $F($B), memory: *mut arena.Arena) -> F(Self(B)) requires F: Applicative` | `sequence`                                                      | `Option`, `Result(_, E)`, `Either(_, R)`, `T[N]`; `types.traverse` over a slice into `memory` | naturality, identity, composition                                       |
| `Category`             | `Self($A, $B)` | `identity(A: type) -> Self(A, A)`, `compose(second: Self($B, $C), first: Self($A, B)) -> Self(A, C)`                                                | `>>>`, `<<<`                                                    | `Function`, `Kleisli(M, _, _)` of a `Monad` `M`                               | left and right identity, associativity                                  |
| `Arrow`                | `Self($A, $B)` | includes `Category`; `lift($transform: fn(item: $A) -> $B) -> Self(A, B)`, `first(arrow: Self($A, $B), C: type) -> Self((A, C), (B, C))`            | `second`, `split`, `fanout`                                     | as `Category`                                                                 | Hughes's arrow laws                                                     |
| natural transformation | none           | a generic `fn(value: $F($A)) -> G(A)`                                                                                                               |                                                                 | `Option.or_error`, `iter.first`                                               | naturality, `check.natural(transform, F, G)`                            |

- [ ] **R-376** A library, `std/check` with `std/test`, not the language: every shape of `std/types` carries its laws,
      R-375, as properties, and `nya test` runs them for every membership the program's own code creates, at probe
      types, `u32`, `String` and a small union, with values drawn by reflection, R-237, and functions drawn as lookup
      tables, as QuickCheck's `Fun` draws them, each law a `test` event named `<Shape>.<law>(<member>)`, R-336. A
      constructor whose `M(A)` is not `Equatable` attaches `observe`, which runs a value on an input to an equatable
      result, a parser on a string; a membership with neither is a `nya check` warning, untested, carrying the `observe`
      to attach as its edit, R-141. A member that meets a shape in compile time code only, R-373, a parser, `Function`,
      `Kleisli` or `Store`, cannot be drawn, so it lists fixed probes, `const Parser.probes := .{ ... }`, on which `nya
      test` checks its laws while compiling, and `nya check` warns at a member with neither probes nor drawable values
      as untested, the same warning. A law that does not hold, a monoid summing `f32` not associative, fails the first
      run, which is the point of testing over proving, and `std/check`'s own tests keep a known-lawless member that must
      fail, so values drawn without varying are caught. `check.natural(transform, F, G)` tests a natural
      transformation's square, `transform(value.map(f)) == transform(value).map(f)`.
- [ ] **R-377** A library, `std/types`, not the language, holds the algebra of types beside the shapes. `Either(L, R)`
      is the coproduct, R-215, variants `left` and `right`, neither implicit, with `fold(on_left, on_right)` and
      `map_right`; `OneOf` is a union, R-120. `Identity` is `distinct(T: type) T`, a constructor `$M($A)` binds, where
      `fn(T: type) -> type { return T; }` is transparent and binds nothing. `Function(A, B)` is the distinct `fn(item:
      A) -> B`, `Kleisli(M, A, B)` the distinct `fn(item: A) -> M(B)`, both built and composed in compile time code,
      R-053, and `constant(value)` is `Function`'s `pure`, a function that ignores its one argument and returns `value`,
      its argument type taken from where it lands, `lookups |> iter.map(types.constant(PORT_DEFAULT))`; a constant
      itself stays a value, never callable, `Store(A, S)` a lookup with its position, and `Predicate(A)` and
      `Comparison(A)` the distinct tests and orders over `*A`. `compose(second, first)` composes functions and
      constructors alike, transparent, `types.compose(Option, Array(_, 4))(u32)` being `?u32[4]`; an opaque `Compose`
      waits for a program that needs a composite's own membership. `absurd(value: noreturn) -> $T` names the cast
      `types.subtype` already allows, R-279. `Iso(A, B)` is `struct { forward: fn(item: A) -> B; backward: fn(item: B)
      -> A; }`, with `swap(iso) -> Iso(B, A)`, `associate`, `distribute` and `unit_left` and no more. `cardinality(T) ->
      Count`, `Count` being `union { finite: meta.Integer; unbounded; }`, exact for `u64[2]`'s 2^128, R-310, written
      over `meta.kind` and `meta.fields`, is 1 for `void`, 0 for `noreturn`, the product over a struct or tuple, the sum
      over a union, one more for `?T`, the power for `T[N]`, and `.unbounded` for anything holding a pointer, slice or
      `String`, so `std/test` enumerates a type of at most 2^16 values instead of sampling it, `std/set` picks a bit set
      for a small enum, and `nya check` counts the values a `switch` leaves. `fold_derive`, `map_derive` and
      `traverse_derive` are opt-in, one line per type, `const Expr.fold := types.fold_derive(Expr);`: the derived fold
      is `Expr.fold(expr: *Expr, $step: fn(node: types.Layer(Expr, $R)) -> $R) -> R`, `types.Layer(Expr, R)` replacing
      each recursive field by `R`, a `?*Expr` by a `?R` and a `Slice(*Expr)` by a `Slice(*R)`, and the fold walks
      post-order with an explicit stack in `context.temporary`, never the call stack, and a derivation refuses a
      parameter in a function's parameter position, naming the field, as `fold_derive` does a slice whose items hold
      nodes, `Slice(**Expr)`.

### Marks and tags

An `@` mark speaks to the compiler; a `#` tag is data a library reads. Both stand before what they annotate. The marks
form one closed list; tags are any struct value or constant, kept with their target and collected by `meta.tagged`.

```nya
const Bounds := struct {
    minimum: f32;
    maximum: f32;
};

const Settings := struct {
    #Bounds.{ minimum = 0, maximum = 1 }
    volume: f32 = 0.8;

    fullscreen: b8 = false;
};

#Command.{ name = "quit" }
const command_quit := fn() -> noreturn {
    process.exit(0);
};

const COMMANDS := meta.tagged(Command);
```

- [ ] **R-073** Marks and tags stand before what they annotate, a declaration, a field, a union's variant, a parameter
      or a return type, and `@trace` also before a block, `@trace("sum") { ... }`, R-134, and each has one job; the
      exceptions are `@single` and `@override_syntax`, which follow the scope line they annotate, R-229, R-270. `@`
      speaks to the compiler and comes from one fixed list, each mark with its argument type and the requirement that
      gives it meaning: `@implicit` on a union variant or a conversion function, R-279, `@precedence`, R-269,
      `@override_syntax`, R-270, `@debug_info`, R-273, `@must_use`, `@align`, `@synchronizes`, `@not`, `@c_import`,
      `@c_export`, `@c_layout`, `@layout` and `@niche`, R-330, `@c_union`, `@c_promoted`, R-227, `@intrinsic`, `@lang`,
      R-401, `@check`, `@link_sized`, `@opaque`, `@serialized`, `@single`, `@deprecated`, `@allocates`, `@trace`,
      `@crash_handler`, `@shader`, the `@gpu` marks of R-092, `@naked`, `@interrupt`, `@section` and `@inline`, R-016.
      The list holds only what the compiler acts on. `#` tags a declaration with data: any struct value, `#Bounds.{
      minimum = 0, maximum = 1 }`, a typed literal, R-102, R-280, a constant, `#context.State`, or a compile time call
      returning one, `#test(.{ cases = 2000, seed = 7 })`, a function whose parameters all have defaults standing bare,
      `#test`, and so a struct whose fields all have them. The compiler keeps a tag with its target and `meta.tagged`
      collects it, R-175; a tag changes nothing by itself, and a library reads it. Tests, benchmarks, invariants and
      expected traps are such tags, `#test`, `#bench`, `#invariant` and `#traps(.bounds)`, of `std/test` and
      `std/bench`, which `language/core` gives every file, R-258. A tag type marks the fields that identify a
      declaration it tags with `#tag.Key`, R-064, `tag` being the prelude's scope of the tags a tag type itself takes,
      R-258. A mark with arguments has one form, `@mark(arguments)`, `@deprecated("use window.create")`. A misspelt mark
      or tag is an undefined name.
- [ ] **R-391** A library check, `std/check`, not the language: `#pure`, a `language/core` tag, says a function's result
      depends only on its arguments and it changes nothing the caller can see, by the rule a clause follows, R-240. A
      `#pure` function takes no `*mut` parameter or capture, writes no context field and reads none but its allocators,
      `context.allocator` and `context.temporary`, R-200, holds no `asm`, R-241, and calls no intrinsic with an effect,
      R-247, and every call it makes, through the call graph of R-246, is to a pure function. Allocation is not an
      effect, and neither is writing a local: a call to a function pure but for its `*mut` parameters counts as pure
      when each of them is `&mut` of the caller's own local, so a pure function may fill a local `DynamicArray` and
      return it. A `@c_import` is pure only when it states `#pure(.{ trusted = true })`, and so is any function whose
      purity the check cannot see, as `std/arena`'s pushes; R-341 counts each trusted one. A violation is an error at
      the `#pure` function, naming the call path to the first impure step. What relies on it: `iter.memoize` caches by
      argument value only `#pure` functions; `iter.parallel_map` and `iter.parallel_fold` take only `#pure` steps; and
      R-376 tests the laws of a membership only over `#pure` operations, listing the rest as untested.

## Reflection and debugging

### Reflection

Every entity of the language is a value at compile time, and at run time `meta.locals()` and `debug.print` show any
value without code written for it. A library walks fields, reads tags and names the enclosing function or module.

```nya
const Settings.clamp := fn(settings: *mut Settings) {
    unroll for field in meta.fields(Settings) {
        if let .some(range) := meta.tag_find(field, Bounds) {
            let value := meta.field_get(*settings, field);
            meta.field_set(settings, field, math.clamp(value, range.minimum ..= range.maximum));
        }
    }
};

const debugging_tour := fn() {
    let distance: f32 = 4.5;
    let visible := distance < 10;
    debug.print(meta.locals());
    io.print_fields("debugging", .{ function = meta.function().name, module = meta.module().name, visible });
};
```

- [ ] **R-072** `std/meta` reflects over declarations: their fields, types, names, marks, tags, sizes and padding, and
      every declaration in the program that carries a given tag. `meta.fields(T)` lists a struct's fields in declaration
      order, as `meta.values` lists an enum's, R-037. `meta.marks(declaration)` lists a declaration's marks as
      `meta.tags` lists its tags, R-175, each a `meta.Mark` of `name`, a `String` without the `@` and with the scope
      that declares it, `gpu.uniform` for `@gpu.uniform(0)` whatever name the module imports `std/gpu` under, a mark of
      the language having its name alone, and of `arguments`; `meta.parameters(function)` and `meta.result(function)`
      read a function's parameters and return type as `meta.fields` reads fields, each with its tags and marks, R-073.
      Each field reads as `field.name`, `field.type`, `field.marks`, `field.tags`, `field.documentation`, `field.span`,
      `field.offset`, `field.size` and `field.padding_after`, in bytes, the bytes after it before the next field or the
      struct's end, and a type's name is its stable symbol, R-025, as `meta.type_info(T).name` gives it, R-225. R-160
      extends it to every entity.
- [ ] **R-160** Everything the language has is a first class value at compile time: `meta.Scope`, `meta.Function`,
      `meta.Struct`, `meta.Union`, `meta.Enum`, `meta.Constant` and `meta.Local`. Each carries its name, type, marks,
      tags, documentation and source location, and a function also its signature, frame size, callers and callees. The
      signature of a generic function holds its parameters' types with their variables still unbound, `*Array($T,
      $count)`, and `meta.pointer(T)` answers for such a type by its outermost form: that one is a pointer, whose
      `target` is `Array($T, $count)` with the variables in it, and `$T` alone is `.none`, since nothing says yet what
      it will be. The frame size is nya IR's own estimate from the frontend, `meta.Function.frame_size_estimate`, the
      same in `nya build`, `nya lsp` and every other tool, never the backend's frame. `meta.function()` names the
      enclosing function: its `name` is the path as written, `Settings.clamp` for an attached function, and a generic
      instance's base name, `largest`, its arguments only in the symbol, R-025, so a trace line `{module}.{function}`
      reads `main.Settings.clamp`. It returns a `meta.Function`, never an option, so a call outside any function is a
      compile error at the call. A `meta.Function`'s fields are `name`, `type`, `marks`, `tags`, `span`, `signature`,
      `frame_size_estimate: u64`, in bytes, and `callers` and `callees`, each a `Slice(*meta.Function)`, and its
      documentation is `meta.documentation(f)`. `meta.declaration("name")` returns a `Slice(*meta.Declaration)`, each a
      union over the kinds, `.union(u)`, `.enum(e)`, `.constant(c)`, `.function(f)`, `.struct(s)` and `.scope(s)`,
      matched with `if let` or one `switch`. `meta.module()` names the scope of the enclosing file, a module, R-026, and
      `meta.scope()` the innermost scope around the call, the file's outside any `scope { ... }`; a `scope { ... }`
      declared in place is named after the constant that binds it, as a function literal is, R-065, and as a file's
      scope is the name of the `const job := scope { ... };` it reads as, R-238, so inside `const geometry := scope {
      ... };` `meta.scope().name` is `geometry`; both are `meta.Scope` values.
- [ ] **R-161** At run time `meta.locals()` is a value holding every parameter and local visible at that point, with its
      name, type and current value, built by the compiler without allocating. `debug.print(value)`, `std/debug`'s,
      prints any value through reflection as one line to standard error in R-209's debug form: fields by name, `Type.{
      field = value }`, strings quoted, unions by their live field, `.circle(0.5)`, slices up to 16 elements and then `,
      ... 4080 more }` for the rest, and `meta.locals()` as `name: Type = value` per local, separated by `, `, so
      `debug.print(meta.locals())` shows a whole scope's locals.

### Debug information, traces and crash reports

Every build carries traces: where an error was made, each `!` it passed, and the stack of every trap. Every crash
report captures each thread's registers and stack in every build, release included, and `nya crash` renders every local
the debug info locates from it. The debugger replays a recorded run, R-163, R-165.

- [ ] **R-162** Every build records where every local lives at every instruction, from the variable locations LLVM's
      `DIBuilder` records, R-069, and writes it as DWARF on Linux and Android, as DWARF in the ELF file on
      `none`, as DWARF in custom sections on `wasm64-web`, and as CodeView in a PDB on Windows, so gdb, lldb, Visual
      Studio and the RAD Debugger read nya programs too. Every build but `release` and `bench` keeps it in the
      executable; `release` and `bench` write it to the separate debug file of R-208, `out/bin/<name>.debug` on ELF
      targets, linked by `.gnu_debuglink`, and `out/bin/<name>.pdb` on Windows, the files gdb, lldb and Visual Studio
      find without flags. Code from an expansion carries
      the lines R-273 gives it.
- [ ] **R-164** Every sound trap, R-121, that reaches `std`'s crash handler in a build other than `release` and `bench`
      prints the locals of the failing frame and the frames above it with their values, and a failed `assert a == b`
      prints both sides, which the crash handler reads from the condition's typed tree, R-251. The locals are rendered
      from the capture of R-208, never by walking the live stack. After an unsound trap, and in a `release` or `bench`
      build, the handler prints the stack, and `nya crash` renders the same locals from the report and the debug info.
- [ ] **R-208** Every trap writes a crash report before the crash handler runs, R-121, in every build, release included,
      in two halves. Capture runs in the crashed process on preallocated memory and raw system calls only, taking no
      lock: it stops the other threads, by signal or `SuspendThread`, then writes the registers, each thread's stack up
      to a cap, 1 MiB by default, the module list with build ids, the trace ring of R-242, the log ring of R-265, the
      notes and the list of what the program held open, R-432, and the trap record. That file is the report. The rings
      are written lock-free per thread, so a trap while holding a mutex leaves the lock held and the capture still
      completes, and a `thread.group`'s sibling workers are stopped by the capture, never joined. Rendering, every
      parameter and local by name and value included, reads the capture back with the debug info, never the live stack:
      in `nya crash <report>`, or on the default handler's sound path, which prints it to the terminal, R-121, R-164. A
      report shows every local the debug info locates and says how many it could not, and a value the optimizer removed
      prints as optimized out. A `release` or `bench` build records where each local lives as it does for R-162 but
      writes it to a separate debug file beside the executable, never into it, so the executable stays lean. A key, a
      password or a token is tagged `#secret`, a library's tag, R-073, `std/text`'s, bound by `const .{ secret } :=
      scope "std/text";`, and wherever a value is shown it reads `<redacted>`: in a hole of any option, before any
      `format` its type attaches, R-209, in a log record, a trace, `debug.print`, R-161, a listing and a crash report,
      where it is captured but never rendered or sent. On a type the tag follows the value everywhere, into every
      struct, list, union and local that holds one; on a field, or a variant with a payload, it hides that part whenever
      its struct or union is shown. It follows no copy of another type: `key.bytes` taken out of a tagged `Key`, or a
      tagged field's value taken out of its struct, is a plain value and shows as one, so what must stay hidden after it
      leaves its struct gets a tagged type of its own. The code that shows values reads the tag as any other,
      `meta.tag_find`; the compiler knows none and writes every tag of a type, of a field and of a variant, its type's
      stable symbol and its value, into the debug info, so `nya crash` and `nya debug`, R-163, hide a `#secret` value
      and can show the other tags. A document is both shown and read back, so whoever writes a type that holds a secret
      through `serde` says which it is, R-177. On `wasm64-web`, where a program cannot read its own stack, the report
      holds the trap record, the trace ring and the JavaScript stack string, and locals only in `debug`, through a
      shadow record of each frame's locals that the compiler emits; this is the one exception the capability table's
      `in-process locals` column states, R-308. The report goes to `out/crash/program/` under `nya run`, to the
      platform's per-user data directory for an installed program, to the origin-private file system on the web and to
      the serial console on `none`. Under `nya watch` a report and every trace frame carry the patch revision, R-352,
      and `nya crash` reads that revision's debug info. `out_of_memory` is raised for an arena budget or a refused
      reservation only: Linux overcommit ends a process with `SIGKILL`, which writes no report, and nothing promises
      one.
- [ ] **R-242** Errors and traps carry traces in every build, release included. The language gives the sites: where an
      `error.Error` was created, through `meta.caller()`, R-063, and every `!` it passes, through `Propagating`, R-036.
      The trace ring is a library, `std/error`, not the language: it records them in a per-thread ring of 4096 sites
      that never allocates. The error's trace handle, `error.Trace`, holds the index and generation of its first site,
      two `u32`, and a trace that later errors overwrote before it printed says how many sites it lost. The stack walk
      is the toolchain's: a trap prints the stack of the failing thread, every frame with its function, file, line and
      column, an inlined frame marked as inlined, an expansion's code at the lines of R-273, and a C frame symbolized
      from the platform's debug info; a release build keeps the line tables and frame pointers for this, R-134, and
      moves only the locals of R-162 to its separate debug file, R-208. A job or thread continues its trace with the
      stack that submitted or started it, recorded at submission, so a trap on a worker shows who queued the work. Error
      traces, stack traces, compile time call stacks, failed tests and failed `requires` entries print one frame a line,
      `path:line:column function`, under `nya watch` with `[revision N]` after the column, R-018, innermost first, which
      editors and the terminal open as links. `result.context(f"...")` writes a note into the ring and keeps the error
      type, or, on an error that carries no trace handle, a `const`-bound union, R-213, converts it to `error.Error`
      there, the wrap site that starts its trace, and returns `Result(T, error.Error)`, so no wrapper union exists, and
      `error.Located` renders a span as compiler diagnostics do, graphical on a colour terminal and plain otherwise. A
      `main` returning an error prints its chain with its notes to standard error, never a debug dump: the default
      handler flushes standard output, then writes to standard error, after any log lines there, R-265, first the
      chain's head, `error: <variant name> at path:line:column`, the site where the error was created, the innermost
      frame outside `std` as a trap's site is, R-121, so `.error(.missing)` names its `.` and a `std` call its callee,
      then one `note: <text>` line per `result.context` note, innermost last, then the frames, one per `!` the error
      passed, in the frame form above; only the head line is fixed. It exits with the error's `exit_code`, R-253: in
      `std` 64 usage, 65 data, 66 no input, 74 I/O, 78 config and what a module states beside them, 1 where none is
      attached. `exit_code` is a constant `u8` attached to a variant's payload type and read from the failing variant's
      payload, 1 where it has no payload or the payload attaches none, so `usage: cli.Usage` exits 64, and 70 or 101 is
      a compile error at the attachment, since a trap in the crash handler and a trap exit with them, R-121. `main` is
      `fn()`, `fn() -> noreturn`, `fn() -> Result(void, E)` or `fn() -> Result(process.Exit, E)`; a return exits 0, the
      `Exit` value or the error's `exit_code`, and any other `main` type, outside `build.nl`, R-008, is a compile error
      at `main`. `std/process` declares `pub const Exit := pub distinct u8;`, so `main` returns `process.Exit.(1)`, a
      chosen code leaving through the normal return and its defers; a bare `u8` is not a `main` result. Outside
      `release` the trace prints with it; a `release` build prints one hint line naming the innermost site,
      `path:line:column`, and prints the whole trace only with `NYA_TRACE=1`. That the ring needs nothing more is the
      acceptance test of R-036 and R-063.
- [ ] **R-163** `nya debug` serves the Debug Adapter Protocol through the hot reload agent, R-018, on every target
      that patches, through QEMU's gdb stub on `none` and through the browser's debugging protocol on `wasm64-web`,
      R-287. Through the agent a breakpoint is the function rebuilt with a stop at that line and patched in, and on
      `none` and web it is the stub's or the browser's breakpoint, so setting one needs no restart on any target. A hit
      shows every local of every frame with its value. A probe is a breakpoint that prints the scope and continues,
      which is printf debugging without touching the code. A condition is a nya expression, checked like any other code.
- [ ] **R-165** Every effect passes through the platform modules, R-130, so `nya debug -record <file>`, which runs the
      program without an adapter, writes each effect's result and the job order of `std/thread`, and `nya debug -replay
      <file>` reruns the program bit for bit with breakpoints. A recording carries the build id, and replay refuses
      another build. Every recorded crossing also records a 64-bit digest of its arguments, which replay compares, so a
      divergence stops with "diverged at crossing N" instead of a silently wrong run. `context.entropy` is recorded like
      any other effect, so a replay draws the same bytes. A `c/<library>` grant, R-130, is either simulated as a table
      or recorded at the `@c_import` boundary with its out-parameters, whose buffer sizes its `.ni` states, R-227; a C
      library that reaches the system on its own and has neither is unrecordable, and `-record` refuses it naming the
      library. No `std` hash or ordering uses addresses. Replay checkpoints `context.state` every N crossings, so
      stepping backwards replays from the last checkpoint, not from the start. A checkpoint of `nya debug` includes the
      pages in which `std/crypto` counts what must happen once, the messages of a channel and the use of a random value,
      which no snapshot of an arena holds, so stepping back over them does not trap. A recording under `nya watch` ends
      at the first patch, since replay needs one build id. `nya test -replay <file>` replays a recording headless and
      reports the first divergence, and refuses a recording of another build naming both build ids. A simulation seed
      replays the same way, through the `repro` line of R-338. Recording and replay run where the capability table's
      `record and replay` column says yes, R-308.
- [ ] **R-273** Each token of an expansion records its origin: an operand's token keeps the user's span, and a
      template's token keeps its definition's span with the id of the expansion. Debug information follows a policy per
      operator: the prelude's glue, the `switch` and `loop` an `if` or `for` becomes, collapses to the line of its use,
      so a step never enters `language/core`, while operand code keeps the user's lines; a user macro is an inlined
      frame, its expansion at the definition's lines, `DILocation.inlinedAt` the use. `@debug_info(.collapse)` or
      `@debug_info(.inline)` on an operator or macro picks, R-073. Diagnostics, R-272, traces, R-242, go to definition,
      rename and hover read the same origins.

## Extending the compiler

### Constructed declarations

Compile time code builds types and scopes from facts it reads, and the caller binds what comes back. Nothing is added
to a scope someone wrote, R-074. A constructed struct may carry its own layout.

```nya
const RangedSettings := meta.struct_make(
    meta.fields(Settings) |> iter.filter(fn(field) meta.tag_find(field, Bounds) is .some(_)),
);
const settings_default := meta.scope_make(
    meta.fields(Settings) |> iter.map(fn(field) (field.name, meta.field_default(field))),
);
```

- [ ] **R-243** `meta.scope_make(entries)` returns a scope, R-238, from compile time tuples of name and value, R-213, a
      value, type, function or scope, so compile time code or a macro, R-255, constructs declarations and its caller
      binds the scope, `const settings_with := setters_derive(Settings);`. `entries` is any compile time sequence: a
      variadic tuple literal, whose elements keep their own types as in R-075's `unroll for`, or an iterator or `Slice`
      of one tuple type, so `.{ ("low", 3), ("Index", u32) }` mixes a value and a type. A function value is a generic
      instance, R-071, named by the entry. It never adds to a scope someone wrote, R-074. A build's message loop may
      hand such a scope to `build.add_scope` at any message, its declarations delivered in the same round or a new one,
      R-260. An entry naming a tagged declaration carries its tags, which `meta.tagged_in` on the made scope reaches,
      R-175.
- [ ] **R-252** `meta.struct_make` takes a layout, each field's offset and the size and alignment, so a library computes
      one: `std/gpu`'s for the mark `@gpu.layout(.std140)` or `.std430`, R-092, and packing. The layout is a trailing
      defaulted parameter, `meta.struct_make(fields, layout: ?meta.Layout = .none)`, `meta.Layout` being `struct {
      offsets: Slice(*u64); size: u64; alignment: u64; }`, one offset per field in the order of `fields`, so a library
      hands over the whole layout it computed, `meta.struct_make(fields, .{ offsets, size = 16, alignment = 16 })`; a
      packed layout is `alignment = 1` with offsets that follow one another, `.none` lays the fields out as a struct
      written in that order, and the field list of R-170 stays unchanged. A struct made so has no clause, whatever type
      its fields and layout were read from, so one with `T`'s fields in `T`'s layout takes input before `T`'s clause is
      asked about it, R-240.

### Typed trees and macros

Code is read and built as typed trees, never as text. A `meta.Expression` parameter reads its argument's tree beside
its value. A function returning `meta.Code` is a macro, its type the only mark: it returns a new tree, which is checked
after expansion like code written by hand, and inside another macro's body a call returns the tree as a value, so a
macro splits into helpers. A macro whose body is one `quote` is a template: a use copies its tree and runs no code.

```nya
const expect := fn(condition: meta.Expression, site: meta.Location = meta.caller()) {
    if not meta.value(b8, condition) {
        warn(meta.source(condition), site);
    }
};

const (timed _ {_}) := fn($label: String, $body: meta.Code) -> meta.Code {
    return quote {
        let started := context.profiler.now();
        $body;
        log.debug(f"{$label}: {context.profiler.now() - started} ticks");
    };
};
```

- [ ] **R-244** `meta.body(function)` returns the typed, read-only tree of a function's statements and expressions, each
      with its type, span and callee, R-160, and where an implicit conversion applies, widening, a pointer read or an
      `@implicit` wrap, the type it converts to. Each node is a `meta.Node`, an intrinsic type, R-247, read as
      `node.kind`, an enum of the statement and expression kinds, `node.type`, `node.span`, `node.callee:
      ?meta.Declaration`, `node.converted_to: ?type` and `node.children: Slice(*meta.Node)`. Compile time code reads it;
      nothing writes it back. `meta.body`, `meta.uses`, R-245, `meta.files`, R-248, and a function's frame size, callers
      and callees, R-160, are read only from `@check` functions, R-246, tag checks, R-175, and message handlers, R-260,
      never from code a constant's type depends on, so a body edit never changes a signature. The tree reads as
      `statements` and `expressions`, the latter every expression of the body in source order, each a `meta.Expression`
      with `type`, `span`, `callee`, a `?meta.Declaration`, `converted_to`, a `?type`, and `origin`, which says whose
      memory a place lies in or a pointer leads to: `own`, a local of the function or what an allocator gave it;
      `handed`, what a `*mut` or a `Slice(*mut T)` among its parameters leads to; or `foreign`, anything else. `stores`
      lists the places the body writes to, the left side of each assignment and what a `&mut` is taken of, so that
      `#pure`, R-391, lets a function fill a list of its own and refuses one that writes through a `*T` it was given.
      What a `@trace` adds is no part of the tree. `meta.written(function) -> Slice(*meta.Written)` returns the body as
      the reader wrote it, before any template is expanded, and `meta.names_bound(scope) -> Slice(*String)` the names a
      scope binds.
- [ ] **R-251** A `name: meta.Expression` parameter receives its argument's typed tree, R-244, beside its value,
      computed at the call as usual, and `meta.value(T, expression)` reads the value; a function that does not return
      `meta.Code` never splices the tree; a `$` splice of its tree in such a function is one error at the `$`, R-142,
      and the `quote` holding it reports nothing more. An argument already of type `meta.Expression`, such a
      parameter, an entry of `meta.body(function).expressions` or of `meta.clause(declaration)`, passes its tree on
      unchanged, as `meta.source(condition)` reads the source of `condition`'s argument. The tree is known at compile
      time and the value at run time, so the parameter takes no `$`. Producing code is a macro's job, R-255.
- [ ] **R-370** `meta.clause(declaration)` returns a declaration's `requires` clause as its entries, each a typed tree,
      R-244, with the names it reads and, for a comparison, its operator and both sides, so a library reads a contract
      without parsing text. A clause stands in the declaration's head, never its body, R-240, so compile time code
      anywhere may read it and a body edit never changes it. Each entry is a `meta.Expression` with `names`, the names
      it reads, and `operator`, a `meta.Operator`, `.none` on an entry that is no comparison, else `.equal`,
      `.not_equal`, `.less`, `.less_equal`, `.greater` or `.greater_equal` for `==`, `!=`, `<`, `<=`, `>` and `>=`; a
      comparison alone has its `left` and `right` sides, and reading either on another entry is an error. `std/test`
      reads it to narrow its draws, R-371.
- [ ] **R-255** A function whose return type is `meta.Code` is a macro, with no other mark: it runs at compile time and
      returns code, a typed tree, never text, carrying its kind: expression, block, statements, arms, pattern, type or
      entries. `.block` is the kind of a `{ ... }` operand, apart from a bare expression, so a template's `requires
      otherwise.kind == .block` takes `else { 2 }` and refuses `else 2`, R-061; an accumulator of statements is
      `.statements`. A call to a macro expands where it stands, except inside the body of another function returning
      `meta.Code`, where it is an ordinary compile time call returning the tree as a value, so a macro splits into
      helpers like any function, `setters_derive` building each entry with `setter_build`. `meta.Code` exists only at
      compile time, never in a run time value. `quote` takes the kind of what it holds, `meta.Code.empty(.arms)` starts
      an accumulator, `code.append(part)` adds a tree of the accumulator's kind, an error at the splice otherwise, and a
      splice is checked against the kind its place takes, a wrong one being an error at the splice. Arms are spliced
      into a `switch` without a `;`, `switch value { $arms }`, since each arm brings its own. A macro's result is an
      expression: a `quote` of several statements it returns is a block expression whose value is its last statement's,
      a hygienic block, R-271. `quote { ... }` builds one, and `$name` inside it places an argument, a `$` parameter of
      type `meta.Code` or a compile time value, the tree of a `meta.Expression` parameter, or a local of the macro. A
      macro never injects a declaration: its caller binds what it returns, `const DoorState.step :=
      machine_derive(DoorState, DOOR[..]);`, and a macro with several outputs returns a scope built with
      `meta.scope_make`, R-243, which the caller binds, `const settings_with := setters_derive(Settings);`. Names follow
      the scope sets of R-271: a name written in a quote never captures or shadows a name of its caller, a name built
      with `meta.name(...)` or spliced in binds in the caller, and a free name in a quote resolves where the macro is
      defined. A macro reaches the caller's locals only through its arguments. The call is checked after expansion like
      code written by hand; an error names the call as written, R-272, the language server shows the expansion on hover,
      an operand spliced twice in both places, and completes inside a `meta.Code` operand by one speculative expansion
      per request with a placeholder name at the cursor, cancelled with the request, as rust-analyzer does, and the
      debugger shows the call as an inlined frame, R-273. It compiles once to native code, R-274. It is Rust's
      procedural macro with what `syn`, `quote` and `darling` add built in: the typed tree to read, R-244, `quote` to
      build one, and tags read as typed structs, R-175. A macro never rewrites a declaration someone wrote, R-074. No
      function returning `meta.Code` is overloaded, R-186, nor is a compile time literal function, R-195: a macro's
      result type is known only after expansion, so overloading could not resolve before it. A macro whose body is one
      `quote` is a template, R-268, which runs no code; unrolling is the separate form `unroll for`, R-275, never an
      overload of `for`. `from_residual` overloads as an ordinary function, one per residual type, R-236. A `meta.Code`
      in a run time `let` is an error at its type annotation where one is written, otherwise at its initializer's first
      token.
- [ ] **R-271** Names in an expansion follow scope sets, as Racket's do. A template's or macro's names are the
      definition's, and operands keep the scopes they were written in, so an expansion never captures or shadows a
      caller's name and a caller's name never reaches the template's. Member lookup on a value, as `for`'s
      `$walked.walk()`, takes the attachment scopes of the expansion site, so an attachment the user's scope declares is
      found. Intended capture goes only through syntax parameters: `current_loop`, `break` and `continue`. A template's
      `loop` gets a fresh label, as a macro's from `meta.label_fresh()`, and binds `current_loop` to it for the
      template's own code and for its `meta.LoopBody` operands only, so a bare `break` in a `for` body leaves that
      `for`, while one in a `meta.Code` operand reaches the caller's loop. `fn` resets `current_loop`, so a `break`
      never leaves a function. A label the user writes stays lexical across any expansion, and a `break` through a
      template's `defer` runs it, R-056. A lazy operand spliced twice outside a loop runs twice. The compiler holds
      these semantics as rustc does, never as a set of scopes per name: each name carries one interned expansion
      context, a chain of marks, and resolves by stripping marks, which suffices because a template binds nothing its
      caller sees except through `meta.name` and the syntax parameters, which alone may keep scope sets. A template's
      free name, one its `quote` does not bind, is looked up in the scope that declares the template, the prelude's or a
      user's alike. Expansions of templates are interned by template and operand shape, in one table for the whole
      compilation, so the uses of a template at one shape share one copy, in two files as in one, until the checker
      types it. Should the P1b frontend gate fail even so, a dated decision may let the checker check the prelude's
      `if`, `and`, `or` and `while` through a built-in rule proven equal to the template by the template expansion
      differential, a stated exception to R-236, decided then with the measured numbers. `std/check` warns, R-144,
      R-246, where a template splices a lazy operand twice outside a loop, at the second splice of it, with a note at
      the use; binding the operand once is the explicit form that silences it.
- [ ] **R-274** A user macro compiles once to native code, R-345 in `COMPILER_SPEC.md`, so a later build and the
      language server call the compiled code, and the interpreter, R-080, stays the reference: compiled and interpreted
      macros return the same tree, which a differential fuzz target checks. An expansion containing a macro call expands
      again, to a depth of 64, past which it is an error showing the expansion chain. The expansion of the call written
      in source is depth 1, so a chain of 64 expansions passes and the 65th is the error, at the call written in source.
      The prelude's macros ship compiled with the toolchain. Every expansion is keyed by the macro's code key, which
      covers everything the macro reaches, plus the hash of its input, so an edit expands again only its own uses and a
      helper edit every use of a macro that reaches it. A template, R-268, is not compiled: a use copies its tree during
      checking. Macros run within the bounds of R-077 and R-078. A vendored package's macros run in the interpreter
      unless the root `build.nl` grants that package native macros, the request `.native_macros` in
      `build.grant_requests`, as it grants platform modules, R-132, R-307, and the expansion is the same with the grant
      and without it; the project's own macros are native by default, but under `nya lsp` only in a project the user
      trusts, R-081. Purity is checked on the nya a macro is written in, but native code that writes out of bounds owns
      the compiler's process, so only the grant decides what runs native.

### Checks, diagnostics and the build's message loop

Project policy is code in the project. A `@check` function reads the typed program and returns diagnostics with edits.
`build.nl` watches each build through a message loop, as Jai's metaprogram does: a handler reports, adds `Builder`
requests and may add generated scopes, and never changes code someone wrote. Tag checks and `@check` functions run over
the same messages.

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
const layering_check := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    return (meta.imports(checked)
        |> iter.filter(fn(edge) layer_index(edge.target.path) > layer_index(edge.source.path))
        |> iter.map(fn(edge) meta.Diagnostic.error(edge.location, "import of a higher layer"))
        |> iter.collect(meta.arena())).or(.{});
};
```

- [ ] **R-245** A diagnostic from compile time code is `meta.Diagnostic`, R-140, with severity, code, spans and edits;
      `meta.Diagnostic.error(span, message)` and `meta.Diagnostic.warning(span, message)` make one of either severity,
      and `meta.Diagnostic.trust(span, kind, message)` one that only adds to the count `kind` of the trust section,
      R-341. Its span is any `meta.Span`: a declaration's, a use's from `meta.uses(declaration)`, which takes a
      `meta.Declaration` and yields one record per use, its `.span` the use's name as written, as `checked.calls` gives
      each call's `.span`, or a byte of a `$` string argument. Every check returns its findings as
      `Slice(*meta.Diagnostic)`, a tag's `check`, R-175, and a `@check` function, R-246, alike. Both are handlers over
      the messages of R-260: a tag's `check` runs on each `.declaration` that carries the tag, and a `@check` at
      `.checked`, so one mechanism runs every check. `meta.fail_at(text, offset, message) -> noreturn` fails the build
      with a diagnostic at that byte of a `$` string argument, and `meta.fail_at_value(view, message)` at a `String`
      view into one.
- [ ] **R-246** A function marked `@check`, of type `fn(checked: *meta.Program) -> Slice(*meta.Diagnostic)`, runs on the
      typed program in every build of a program that imports its scope, single files included, and its edits are what
      `nya fix` applies, R-141, R-245. `meta.Program` reads the typed program, R-244: its declarations,
      `checked.calls(function)` with each call site's span, the call graph of R-053, and the import edges,
      `meta.imports(checked)`, R-248, each with `source`, `target` and `location`. `source` and `target` are
      `meta.Scope` handles, each with `.path: String`, the path as `scope "..."` names it without the extension, so a
      check compares `layer_index(edge.target.path)`. An edit is `meta.Edit.of(.{ span, text, applicability })`, R-141,
      R-336, carried by `meta.Diagnostic.error(span, message, .{ edits = .{ ... } })`. A `build.nl` that declares or
      imports a `@check` runs it over every executable it builds, and there is no `build.add_check`.
- [ ] **R-260** `build.nl` watches each executable's build through a message loop, as Jai's metaprogram does:
      `for message in build.messages(builder, game) { switch message { ... } }`, `game` being what
      `build.add_executable` returned. `build.messages` takes a subscription,
      `build.messages(builder, game, .{ kinds = .{ .declaration, .checked }, tags = .{ System } })`, and the loop
      receives, and depends on, only the messages it subscribed to; `tags` narrows `.declaration` to declarations
      carrying one of those tags, and the default subscribes to `.file`, `.checked`, `.linked` and `.complete`, so a
      loop that never asks for declarations or instances never reruns for them. Tag checks and `@check` functions
      subscribe to what they read, their tag's declarations and `.checked`. Each message is a `build.Message`, and each
      subscribed one arrives once, in this order:

      - `.file(file)` for every source and `.ni` file, once each, at its first visit in a depth-first walk of the import
        graph from the root, each file's imports in the order their lines stand, R-024.
      - `.declaration(declaration)` for every checked declaration, files in that order and each file in source order,
        then every generic instance and constructed type by stable symbol, R-025, R-065.
      - `.diagnostic(diagnostic)` for every diagnostic of checking and of tag checks, R-175, by file, line and column.
      - `.checked`, once every file that is not pending is typed, every scope added before it included.
      - `.diagnostic(diagnostic)` for every diagnostic of the `@check` functions, R-246, which run at that `.checked`,
        R-245, by file, line and column.
      - a further round for each round that added a scope at or after its `.checked`, or added one a pending file
        imports: the pending files' `.file` messages, then that round's `.declaration` and `.diagnostic` messages in the
        order above, then a new `.checked` and the diagnostics of its `@check` functions.
      - `.linked(artifact)`, the executable's path, size and hash, only when no error came before. `nya` writes the
        executable after it.
      - `.complete(outcome)`, last: success or failure, with the counts of errors and warnings.

      A `.file` message's `file.span` covers the whole file from byte 0, so a report at it stands at `file:1:1`, above
      any `//!` comments the file opens with, R-122.

      A `.file`'s value carries `path` and `span`; a `.declaration`'s carries `name`, an instance's being its
      generic's, and `symbol`, its stable symbol, R-025; `artifact` carries `path`, `size` in bytes and `hash`, the
      xxh3-128 of the executable's bytes; `outcome` carries `success`, `errors` and `warnings`.

      The order is a function of the source alone, never of thread count, timing or the cache, so a parallel build and a
      replayed cache deliver the same stream. A handler is compile time code, R-078. It reads every message and, through
      `meta`, everything a `@check` reads, R-244. It reports with `build.report(builder, diagnostic)`, R-245, and an
      error fails the build. It adds `Builder` requests, carried out after `main` returns, in order. At any message it
      may add a generated scope, `build.add_scope(builder, "generated/bindings", scope)`, a constructed scope of R-243,
      or a `scope { ... }` written in `build.nl`, R-238, whose declarations carry the tags written in its source, that
      the program imports under that path, and the build's journal records it with that message, so a replay
      reproduces it. A scope added before `.checked` is checked and delivered as `.declaration` messages right after
      the message that added it, and `.checked` waits until it is typed. A scope added at `.checked` or later starts a
      new round: its `.declaration` messages, then a new `.checked`. Rounds repeat until a round adds no scope, each in
      the canonical order, bounded by the `round_limit` the executable's options state, R-067: a build that adds a
      scope at or after `.checked`, or one a file imports, states it,
      `.{ name = "game", root = "src/main.nl", round_limit = 4 }`, and a round past it, or a second round without it,
      is an error naming the scopes that round added; a round that only delivers pending files counts as any other. A
      path is added once: a second `build.add_scope` with the same path is an error naming both messages. A path that
      names a file or directory of the project, its `vendor/` included, or whose first segment names a folder of the
      toolchain's `lib/` or a binding of `lib/bindings/`, R-021, R-403, is an error at the `build.add_scope` call,
      naming that file, since its scope is one someone wrote, R-074, R-021. A file importing a generated path is
      pending, Jai's placeholder rule made deterministic: the import names the path, so the dependency is syntactic, the
      file is left out of the round's walk, and its `.file` and `.declaration` messages arrive in the round after the
      one whose handler added the scope, so no check ever waits on a message and the loop cannot deadlock. A generated
      scope may import another, and the rule applies transitively; a pending import no handler has added by the last
      round, a cycle of pending imports included, is the missing-import error. A scope added in round `n` may not hold a
      declaration tagged with a type whose `meta.tagged` set was read in a round before `n`, R-175: that is an error at
      the `build.add_scope` call that added the scope, naming the tag, the reader and the scope, the reader's
      `meta.tagged` read its second span, so a set never misses a member or changes after a handler read it. It
      never changes code someone wrote: it inserts no source text, adds no declaration to an existing scope, sets no
      constant, R-074, and silences no warning, R-144. A request may not write a file the build reads as source or
      through `file.embed`, R-105, such a request being an error at the call that made it, naming the file, so no output
      of one build is input to the next. Options and grants freeze at the first `build.messages` call, and changing them
      later is an error, reported at the call that changes them, its site being `meta.caller()`, R-063. The step budget
      of R-080 counts per message, a journal replay charging the steps it recorded, and one executable's stream never
      waits on another's. The language server runs the loop on save, never per keystroke, to its last `.checked`, then
      `.complete`, never `.linked`, R-081, and shows the last journal's diagnostics meanwhile. Under hot reload the loop
      runs off the patch path, R-016, and its errors are reported without undoing the patch. The loop is core from the
      compile time phase, P5: tag checks, R-175, and `@check` functions, R-246, are its handlers.
- [ ] ~~**R-076** `build.nl` may register checks that receive every typed declaration and the call graph.~~ Replaced
      by R-246 and R-260: policy is a `@check` function, and the build watches itself through its message loop.

### Intrinsics and language hooks

A few hooks let `std` write what other languages build in: intrinsics lower to backend operations, the bitwise
operators are ordinary attached functions, every `.{ }` literal builds through its type's hook, the executable's root
is a `std` function, the compiler finds a short list of `std` declarations by their `@lang` mark, and
`@synchronizes` opens a type to threads.

```nya
const squares_fill := fn(squares: Slice(*mut u64), first: u64, tally: thread.Mutex(u64)) {
    for index in 0 .. squares.count {
        squares[index] = (first + index) * (first + index);
    }
    tally.locked(fn[squares](total) { *total += squares.count; });
};

let started := atomic.Atomic(u32).{};
started.add(1, .relaxed);
```

- [ ] **R-401** A declaration of `language` or `std` marked `@lang(.name)` is a language item: the compiler finds it by
      that mark, never by its name or path, checks each item against its row in `COMPILER_SPEC.md` when its declaring
      file loads, and reports a duplicate or mistyped item as an error at the declaration, and a missing one where the
      compiler first needs it, naming the row. Only `language` and `std` mark one: a `@lang` mark in a file outside the
      two packages is an error at the mark. The table, with R-247's intrinsics, is every place the compiler calls into
      `std` or reads a `std` declaration: `void`, `noreturn`, `Branch`, `Option`, `Result`, `error.Error`,
      `error.Trace`, `String`, `char`, `Slice`, the `(.{ _ })` hook, the two literal hooks, `widen`, `types.converts`,
      `types.subtype`, `Fallible`, `Sendable`, `std.Context`, the executable's root, `meta.Location`, `meta.Trap`,
      `meta.TrapKind`, `meta.Kind`, the kinds of `meta.Code` and `meta.Node`, `testing.boundary`, `testing.Test`,
      the prelude's `test`, `tag.Key`, the precedence groups and their names, and the `@gpu` marks; `tail`, `todo` and
      `bench.keep` are no items, since the compiler never finds them: `meta.tail_call`, `meta.hole` and the intrinsic
      `bench.keep` are what it reads. An untyped literal in an annotation, `@c_import(.{ library = "c" })`, is a use of
      `literal_struct` like any other. `from_residual` is found by name on the return type, R-236, as a shape's
      `induced`, a tag type's `check` and a tag's `label` are, COMPILER_SPEC's Language items. These are items the
      compiler supplies: `meta.TrapKind`, R-121, `meta.Kind`, R-279, the enums of a `meta.Code`'s and a `meta.Node`'s
      `kind`, R-255, R-244, with `.block` and the statements' keywords, and the names of the precedence groups, R-269.
      No source declares or marks a supplied item; a program reads one with a name, `meta.TrapKind` or `meta.Kind`,
      through its binding of `std/meta` as any `pub` declaration there, and a declaration of that name in `std/meta` is
      the duplicate error above, at the declaration. A type whose values the compiler builds and whose declaration
      writes no member, `meta.Declaration` with its `.union`, stays an intrinsic, R-247. An item may have a native
      implementation, used where it runs per node or before the interpreter exists, so P2's overload resolution applies
      `types.subtype` and `types.converts` before P3's interpreter runs nya: its `std` body is then the reference, and a
      differential test holds the two equal on generated inputs. A new item is a table row and a dated decision, so a
      search for `@lang` lists every crossing `std` declares and the table's `supplied` rows the rest.
- [ ] **R-247** A function marked `@intrinsic("name")` has no body and lowers to the named backend operation, as
      `@c_import` lowers to a C call: wrapping and checked arithmetic, atomics, volatile access, target features. It
      runs at compile time where the interpreter implements it, R-077. Only `std` declares intrinsics. `std/meta`
      declares every `meta` primitive this way, `@intrinsic("meta.fields")`, implemented by the interpreter alone, so
      one form serves backend operations and reflection, and `std/meta` lists the whole primitive set in nya. An
      intrinsic is marked `@intrinsic("name", .{ effect = true })` when it reads or writes outside its arguments:
      atomics, volatile access, `meta.trap`, `meta.check`, the cycle counter and the others COMPILER_SPEC, Intrinsics,
      lists. Arithmetic, conversion and `meta` reads are pure. A type whose values the compiler builds or reads,
      `meta.Code`, `meta.Diagnostic`, `meta.Program`, `build.Message` and `build.Mode` among them, is declared the same
      way, `@intrinsic("meta.Diagnostic")`, a handle whose fields and constructors are intrinsics. COMPILER_SPEC's
      Intrinsics table lists every name, and an intrinsic it does not list is an error at the declaration, as a missing
      item is, R-401. An operator's intrinsic is named by the rule its precedence group is, R-269: full words, the
      group's name where the operation is alone in its group, `u8.bit_and` in `.bit_and`, and a variant's qualifier
      last, `u8.compare_less` in `.compare`.
- [ ] **R-248** `meta.imports(scope)` lists a scope's imports, `meta.imports(checked)` a `@check`'s import edges, R-246,
      `meta.files()` the project's files, and an executable's root is a function of `std` chosen by build mode, which
      calls `main`, the test root or the bench root, a language item, R-401. A root never inlines the project's `main`,
      so an edit of it generates the project's modules alone again. So is `language/core`'s `Slice`, R-277: the overlap
      check of one call's `*mut` and writing slice arguments, R-087, reads a slice's start and count as its byte range,
      and a batch receiver, R-185, is a `Slice` of the receiver's type. Nothing else about slices is a compiler rule.
- [ ] **R-249** The bitwise `& | ^ ~` are operators like the rest, R-192, and a type attaches the `(.{ _ })` hook,
      R-280, to be built from a `.{ }` literal: `Array` fills its storage, `Slice` places a constant array, and
      `flags(E)` sets its bits. R-116 and R-118 then name no library type. The hook is a macro over the type to build
      and the literal, `const T.(.{ _ }) := fn(T: type, literal: meta.Literal) -> meta.Code`: `literal.is_list` tells an
      element list from a field literal, `literal.elements: Slice(*meta.Expression)` holds a list's elements and
      `literal.fields: Slice(*(String, meta.Expression))` a field literal's names and values, R-280.
- [ ] **R-250** A struct marked `@synchronizes` may be written by its own scope's functions through `*T`. A type crosses
      to another thread only if its type is in the induced shape `Sendable`, R-237. Scalars, `@synchronizes` types and
      every struct, tuple, array or union of members are members; a constant crosses by its name, which every thread
      sees, R-070, never as a pointer. Any other `*T`, `Slice(*T)`, `*mut T` or `Slice(*mut T)` crosses only as a
      capture of a worker literal of one `thread.group`, a group of threads that all end before the call returns, so
      what they capture outlives them, R-053. Nothing checks the captures of one group's workers against each other,
      neither the compiler nor an assert: the halves of `slice.split_at_mut` pass. Overlapping writes are found by the
      race detector of R-297 in `test` and `fuzz` builds, never by a check of the release program. `thread.start` takes
      `Sendable` values only: `thread.start(.{ name, context }, fn[captures]() { ... }) -> Result(thread.Thread,
      error.Error)` starts a thread as `workers.spawn` does, `handle.join()` waits for it and takes over its arena,
      R-200, and a capture whose type is not `Sendable` is a compile error at the capture.
- [ ] **R-297** A library, `std/sim`, over one compiler hook, R-259: `test` and `fuzz` builds carry a happens-before
      race detector. The compiler instruments every load and store that may reach memory another thread can see,
      anything but a local whose address never escapes, as LLVM's ThreadSanitizer pass does, and `std/sim` keeps
      FastTrack-style shadow state per location. Every crossing is a happens-before edge: lock and unlock, an atomic
      release and the acquire that reads it, thread start and join, channel send and receive, `thread.group` begin and
      end. Two conflicting accesses that happens-before leaves unordered are a finding with both stacks and the seed, in
      any schedule, whether or not they interleaved in the run, R-224. So a pointer kept past `mutex.locked`, R-235, a
      flag written without an atomic, a publish without `.release` and overlapping captures of one group's workers are
      found the same way, wherever the pointer travelled: a capture, a channel, a mutex payload, a job queue or the
      context. An `Atomic` field of a `@c_layout` struct that C also writes is outside the detector's guarantee, since
      C's side is not instrumented. A pointer into another thread's `temporary` arena is valid only until that thread
      resets it; the detector does not report it, and the poisoning of R-188 does. It runs where the capability table's
      `simulation` column says yes, R-308. That it needs nothing more is the acceptance test of R-235 and R-259.

## Memory

### Null and zero

A pointer is never null, R-254, and absence is always written `.none`, R-120. Zero-initialization is a value of the
type, never its absence. The one overlap is a pointer: its zero is the null address, which only `?*T` holds, as
`.none`.

```nya
// Every slot starts `.none`, the default of `?T` and here its zero too, since a pointer's zero is the null address.
// `count` starts at the value `0`.
const NodeWalk := struct {
    pending: (?*TreeNode)[TREE_DEPTH_MAX] = .{};
    count: u64 = 0;
};
```

- [ ] **R-266** Null is not zero, except for pointers. `meta.zero(T)` gives a value, never absence, by the table of
      R-117, which is the one statement of each type's zero. A `String` views bytes through a pointer as a slice does,
      R-277, so its empty value is `""` or `.{}`, never a zero. `meta.zero(*T)` and `meta.zero(*mut T)`, pointers never
      null, R-254, are compile errors, as is the zero of a type that holds one outside an optional, while
      `meta.zero(?*T)` and `meta.zero(?c_fn(...))` are `.none`. `meta.zero(handle.Handle(T))` is a compile error, never
      `.none` and never a `tag` trap, since generation zero is its niche, R-187. Every other optional carries a tag,
      except a type with a declared `@niche`, R-330, `?Slice(*T)` and `?String` included, so zero bytes in it never read
      as `.none`, R-120. A declared default is preferred over zero bytes: `meta.default(T)` is the declared default
      where `T` has one and `meta.zero(T)` only where it has none, and containers, R-117, fill with it, so zero bytes
      are the fallback for a type with no declared default and a zero value.

### Handles and arenas

Memory is managed by hand through arenas the caller passes. `std/handle` and `std/arena` are libraries, and these
requirements are acceptance tests: they hold with no language feature beyond the ones they name.

```nya
const memory_tour := fn(memory: *mut arena.Arena) -> Result(void, error.Error) {
    // A mark gives back everything allocated after it when its block ends.
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);

    // Sixteen zeros, the default of `u64`; `push_uninitialized` skips the fill on a hot path.
    let numbers := memory.push_slice(u64, 16)!;
    numbers[0] = 1;
};
```

- [ ] **R-187** A library, `std/handle`, not the language: it keeps values in a pool of slots, each with a generation
      counter, starting at 1, `Handle(T)` being `@niche(0)` over `struct { generation: u32; slot: u32; }`, R-330, and
      hands out `Handle(T)`, R-048. `handle.Pool(T)` is made by `.{}`, capturing `context.allocator` as every container
      does, R-277, and has `insert(value) -> Result(Handle(T), arena.OutOfMemory)`, `free(handle)`, `get(handle) -> *T`,
      a `walk` yielding `(Handle(T), *mut T)`, and `destroy()`, which ends the pool. A `free` takes effect at once,
      under a walk too: the handle is stale and the count drops. Only the slot's reuse waits, while a walk stands on it,
      so the value stays readable through that walk's pointer until its next `next`, R-231. Each slot counts the walks
      that stand on it, and a freed one is given back when the last of them moves on or ends, so any number may wait. A
      walk's `end`, R-194, does that however its `for` was left, and a walk stepped by hand does it at its next `next`
      or its `end`. A walk that never ended keeps what waits under it until the pool's `destroy`, which logs each such
      walk in `debug`, `dev`, `test` and `profile` builds. `Walk.end` carries no `#resource.Release`, R-318, since it
      may run twice. A walk copied while it stands on a value traps with kind `assert` when both copies move on or end.
      Reading through a handle whose slot was freed or reused traps. Generations are 32 bits, and a slot whose
      generation would wrap is retired for the rest of the process. A pool used again after `destroy` starts above the
      highest generation it gave out, so a handle from before never reaches a value from after. A handle is the form of
      a reference kept past a call that may outlive its target; a raw pointer is the form used where the target outlives
      it. `handle.Pool(T).create(.{ memory })` makes a pool holding its allocator, `?*mut arena.Arena`, as every `std`
      container does, R-277; `pool[h]` reads and writes the value through `(_[_])`, as `std/index` indexes storage,
      R-379, a freed or reused slot trapping with kind `handle`, R-121. The creation option `first_generation: u32`, 1
      by default, starts every slot's counter, so a test reaches a slot's retirement in a few calls. That it needs
      nothing more is the acceptance test of R-048, R-185 and R-194.
- [ ] **R-379** A library, `std/index`, not the language: references into data-oriented storage as typed indices.
      `Index(T)` is a struct of one `u32` field and `Index(T, W)` one of width `W`, `u8`, `u16` or `u64`, each
      `@niche(W.maximum)`, R-330, and no member of `Integer`, so `?Index(T)` stays 4 bytes. `std/index` declares free
      operators, R-192, since an attachment to another scope's type with a name it attaches is R-222's error: `(_[_])`,
      reading and writing, over a `DynamicArray(T)`, `Array(T, N)`, `Slice(*T)` or struct-of-arrays column of `T` and an
      `Index(T)` or a `Range(Index(T))`, and `(_ .. _)` and `(_ ..= _)` over `Index(T)`. It declares no other operator,
      so arithmetic on an index and indexing by a `RangeInclusive(Index(T))` are type errors. A container of `T` is
      indexed by an `Index(T)` or any integer, R-278, never by an `Index` of another type, so `nodes[edge]` with
      `edge: Index(Edge)` is a type error; `push` returns `Result(Index(T), E)`, the new element's index;
      `Range(Index(T))` is a run, and indexing by it gives a slice. `Relative(T, W)`, `W` `s32` by default, is a pointer
      stored as the signed byte offset from its own address to its target, read with `.get()` and pointed with
      `relative.set(target: *T)` through a `*mut Relative(T, W)` already in place, which traps with kind `overflow` when
      the offset does not fit in `W`, R-121, for blobs that are mapped, serialized or kept across a hot reload, R-016;
      it is not `Plain` to copy elsewhere, R-237, since a byte copy moves its base. An index carries no container:
      reading through one always names the storage, so nothing global is implied. `Handle(T)`, R-187, stays the form for
      slots that are freed and reused, and uses generation zero as its niche. A file indexing by an `Index(T)` imports
      `std/index`, an import that counts as used, R-124, and without it the error's `certain` help writes the import,
      R-141.
- [ ] **R-392** A library, `std/persistent`, not the language: immutable containers that share structure, so an update
      returns a new version and every older one stays valid. `persistent.List(T)` is a cons list, `prepend`, `head` and
      `rest` in O(1); `persistent.Vector(T)` a 32-way trie with a tail chunk, `get`, `set` and `push` in O(log32 n),
      relaxed radix balanced concatenation deferred until a measured need; `persistent.Map(K, V)` and
      `persistent.Set(K)` a hash array mapped trie over `Hashable` keys, R-226, hashed with `hash.of`, unseeded, which
      iterates in hash order, so equal maps iterate alike, where `map.Map` keeps insertion order. Each holds its
      allocator, `?*mut arena.Arena`, as every `std` container does, R-277, and `count: u64`, its number of elements,
      entries or members, read in O(1) as `version.count`, as a slice's is, a `List` node keeping the count of the list
      it heads; `persistent.Vector(T).create(memory)` and its siblings make the empty version, and frees no node: a
      version lives until its arena resets or its mark ends, R-187's handles being the form for data freed piece by
      piece. Updates are `#pure`, the arena push trusted, R-391, and trap with `out_of_memory` when the arena is full,
      R-216, so versions chain: `empty.push(10).push(20)`. `List` and `Vector` meet `Functor`, `Foldable`, `Traversable`
      and `Monoid` under concatenation, R-375, and `Map(K, V)` meets no `Functor`, since `$A` binds `K`, R-374,
      `map_values` mapping its values; it meets `Foldable` and `Monoid` under left-biased union. `version.transient()`
      is a builder through `*mut` that edits in place the nodes it copied, for a batch of updates, and `.persistent()`
      seals it in O(1), after which a write through the builder traps. Every other operation takes the name
      `list.DynamicArray` or `map.Map` gives the same operation, R-277, and the names above stand where those containers
      name none. Property tests run each container against its unshared model, `DynamicArray` or `map.Map`, with every
      older version checked unchanged, and `benches/persistent` measures each against that model.
- [ ] **R-188** A library, `std/arena`, not the language, over one compiler hook, R-259.
      `arena.Arena.create(.{ capacity_bytes })` reserves an arena, returning `Result(arena.Arena, arena.OutOfMemory)`,
      which fails when the system refuses the reservation, and `destroy` releases it; `push`, `push_slice`,
      `push_uninitialized`, `scope_begin`, `scope_end` and `reset`; `child()`, an arena of the same capacity for another
      thread, and `adopt(child)`, which takes one over: what it holds stays where it is, counts toward no capacity of
      the adopting arena and is released by that arena's next `reset` or `destroy`, or by the `scope_end` of a scope
      begun before; a push fails with `arena.OutOfMemory`, `union { out_of_memory; }`. In `debug`, `test` and `fuzz`
      builds, where the capability table's `address sanitizer` column says so, R-308, the compiler adds LLVM's
      AddressSanitizer instrumentation, HWASan on `aarch64` Android, and `std/arena` and `std/handle` call its poison
      and unpoison interface instead of unmapping or protecting pages: a freed block, a redzone after each push into an
      arena block and a reset arena are poisoned. So a pointer to a stack local kept past its frame, through the
      sanitizer's fake stack, a pointer into a `std/list` or hash map buffer kept across the push that grew it, a stale
      pointer into an arena reset and refilled, and an overflow inside one allocation or arena block trap with kind
      `memory`, R-121, the sanitizer's report routed through its death callback into the capture of R-208, printing the
      allocating and the freeing stack. Freed memory is handed out again only after a quarantine of `Q` bytes, an
      arena's own bytes included: the bytes `scope_end` and `reset` give back stay poisoned for `Q`, and the arena
      refills from fresh address space reserved beyond `capacity_bytes`, which counts live bytes only; `Q` is
      `quarantine_bytes`, a field of the executable's options written as `checks = .off` is,
      `build.add_executable(builder, .{ ..., quarantine_bytes = 1073741824 })`, 1 GiB by default, so a long debug
      session or soak test stays inside its address space. A double free is a finding of AddressSanitizer and traps with
      kind `memory`, status 101, R-121; a leak found at shutdown prints its report, with the stack that made it, R-318,
      to standard error and leaves the program's exit status unchanged, since `nya run` exits with the program's own
      code, R-337. A release build tracks no raw pointer and quarantines nothing; where the `memory tagging` column says
      so, `std/arena` may enable tagging in release as hardening, never as a guarantee. That it needs nothing more is
      the acceptance test of R-185 and R-200.
- [ ] **R-328** Every `std/arena` push is filled with `meta.default` of its type, R-117, so a pushed slot reads as a
      value the program could have built. `memory.push_uninitialized(T, count)` skips the fill and otherwise returns
      what `push_slice(T, count)` returns, a writing slice in a `Result` that fails with `arena.OutOfMemory`, and gives
      `meta.storage` semantics, R-277, its initialization mask and all, so no second rule exists; in `debug`, `test` and
      `fuzz` builds its bytes are `0xaa` until written, never zero, so a missed write shows, and the interpreter traps
      on reading one before it is written, with kind `uninitialized`, R-121, R-277.
- [ ] **R-189** A library, `std/arena`, not the language: a scratch arena never aliases the arena a function returns
      into: a function that takes an output arena and asks `std` for a scratch arena gets one that is not that arena,
      an assert at run time at the call that traps, R-121, never a compiler check. `arena.scratch(output: *mut
      arena.Arena) -> *mut arena.Arena` is that request: it returns `context.temporary`, or a second scratch arena of
      the thread when `context.temporary` is `output`, and its assert that the result is not `output` stands at the
      call. That it needs nothing more is the acceptance test of R-185 and R-200.
- [ ] **R-318** Libraries, `std/arena` and `std/test`, not the language: three kinds of leak and a double release, each
      reported with the
      stack that made it. A resource: a live instance of a type whose release function, the attached function tagged
      `#resource.Release`, was never called on it, so domain verbs, `close`, `commit`, `rollback`, are exact releases;
      its constructors are associated functions of the type, `thread.Mutex.create(u64, 0)` and `file.File.open(path)`.
      An allocation from a freeing allocator that was never freed. Arena growth: an arena past the byte budget it may
      declare per reset, `context.temporary` per frame or request by default, which finds the server arena that grows
      every request although it frees by reset. The check runs at the end of each test, also of one that trapped, over
      its context before it is discarded, R-334, of each `sim.run`, of each `thread.group` for its workers' arenas, and
      after the last `#program.Shutdown` function, R-206; a `#traps` test skips it, R-207. The budget is a creation
      option, `arena.Arena.create(.{ capacity_bytes, budget_bytes_per_reset })`, fixed as `capacity_bytes` is, and the
      freeing allocator is `std/heap`'s `heap.Heap`, with `allocate(T, count)` and `free(slice)`, so `std/arena` stays
      arena-only. That it needs nothing more is the acceptance test of R-185, R-200 and R-259. A double release, a
      `#resource.Release` function called a second time on one resource, through a copy of a handle such as
      `thread.Mutex` included, R-235, is a finding of the same checker, "double release", printed with both releasing
      stacks: it fails the test, exit 1, in `test` and `fuzz` builds, and traps with kind `memory` in `debug`.

## Systems

### Bare metal and generated code

These requirements cover kernels, firmware and code generated at run time: a function with no frame,
named sections, device memory and a JIT. Each keeps the exact call graph except where it says so.

- [ ] **R-180** A function marked `@naked` has a body of one `asm` block and no prologue, epilogue or frame. `nya`
      assembles it through LLVM for each target architecture. It uses the C calling convention unless it is also marked
      `@interrupt`, R-073, which gives it the target's interrupt entry convention; no other convention is written. A
      `@naked` function whose block names another architecture is checked and left out, and a call that the program
      reaches on that target is an error at the call naming the block's architecture. `@naked @interrupt` takes no
      parameters: `nya` supplies the frame pointer that LLVM's `x86_64` convention asks for, and the assembly handles an
      error code itself. `@interrupt` without `@naked` is the handler of R-181, whose body is nya, and a call in it to
      anything but `std/mmio` and `Atomic`, R-202, is an error naming the function called. `@interrupt` exists on
      `x86_64` and `riscv64` only, where LLVM has an interrupt convention; on `aarch64` the exception vector table is a
      `@section` of `@naked` functions, and `@interrupt` there is an error saying so. `wasm64` has no naked functions,
      so `@naked` is an error there, R-285. The checker treats it as a call it cannot see into: it proves nothing about
      it and the call graph ends there, so `nya query callees` of it answers an empty list, R-340. Interrupt entries,
      context switches and system register access on the `none` target are written this way.
- [ ] **R-181** `@section("name")` places a function or constant in a named section, and `build.nl`
      states the memory layout of a `none` executable: where each section loads, its alignment and the entry symbol,
      which is the executable's entry, so a `none` program always has a `build.nl`, R-288.
      The layout is the executable's option `layout`, a `build.Layout` of `entry`, a stable symbol, R-025, `stack_size`
      and `sections`, each a `build.Section` of `name`, `address` and `alignment`: `build.add_executable(builder, .{
      name = "kernel", root = "src/main.nl", layout = .{ entry = "kernel.start() -> noreturn", stack_size = 65536,
      sections = .{ .{ name = ".text.boot", address = 0x80000000, alignment = 4096 } } } })`, and a `none` executable
      without one is one error at its `add_executable`. Reads and writes of device memory go through `std/mmio`, whose
      calls the backend never merges, reorders or removes. Its accesses are volatile intrinsics, and the one that
      reaches address zero, an interrupt vector table on many cores, is emitted in a function marked
      `null_pointer_is_valid`, so LLVM never deletes it, R-254. An `std/mmio` access is never a crossing of
      `context.threads`, and the simulator does not run on `none`, R-308, so `std/mmio` has no effect table. An
      interrupt handler gets a dedicated context per interrupt level, with no allocator and no effect table, reaching
      only `std/mmio`, and shares data with the program only through `Atomic`, R-202, or a critical section that masks
      the interrupt. `mmio.at(T, address: u64) -> mmio.Register(T)` makes a typed device handle, a distinct type no
      plain load reads, read by `mmio.load(register) -> T` and written by `mmio.store(register, value)`, so every device
      access stays visibly volatile and address zero needs no `?*T`; an `Atomic` over a `Register` is R-333's compile
      error.
- [ ] **R-182** `std/jit` is a platform module, R-130, granted in `build.nl` like any other. It maps
      memory writable, then executable, never both at once, and calls code it holds through a typed handle. It does not
      exist on `wasm64-web`, R-285. It is the one place a function is called that the program did not declare, so the
      exact call graph of R-053 holds everywhere except the calls through it, which `nya build` lists.
      `jit.map(capacity: u64) -> Result(jit.Region, jit.Error)` maps a writable region, `jit.write(region, offset,
      bytes)` fills it, `jit.seal(region) -> Result(jit.Code, jit.Error)` makes it executable and no longer writable,
      and `jit.function(code, offset, F) -> jit.Function(F)`, `F` a function type such as `fn(u64) -> u64`, is the typed
      handle, called as a value, so W^X shows in the types.
- [ ] **R-305** LLVM calls `memcpy`, `memmove`, `memset` and `memcmp` for aggregate copies even where the source has
      none, so `language/core` defines the four in nya for `none` and `wasm64-web`, and the C library's are used
      elsewhere. compiler-rt's builtins, `u128` division and float conversions among them, are compiled from vendored
      source by the embedded clang once per target, cached, and linked into every executable. A `none` executable that
      still reaches an undefined builtin is a link error naming the call site LLVM created, never a silent pull of a C
      library. Stack probes are on for every target but `none`, where the layout of R-181 states the stack size,
      `stack_size` and a guard is the program's. So on a target whose capability table has guard pages, R-308, a frame
      larger than the guard touches it first and traps with kind `stack`, R-121, never writing past it.

# Toolchain and build

## The nya command

### One executable

`nya` is the whole toolchain: compiler, linker, formatter, language server, test runner and documentation writer. It
needs nothing installed beside it on any host. The compiler and the language server share one incremental database, so
the editor computes what the build computes.

| command                                                     | does                                                                 |
| :---------------------------------------------------------- | :------------------------------------------------------------------- |
| `nya build [path] [kind] [-target t]`                       | compile to `out/bin/<name>`                                          |
| `nya run [path] [kind] [-target t] [-- args]`               | build and run                                                        |
| `nya watch [path] [kind] [test] [-target t] [-- args]`      | build, run and patch every saved change in `debug` and `dev`; `test` reruns the affected tests after each patch |
| `nya check [path] [kind] [-target t]`                       | parse, check, run the `@check` functions and the message loop; `release` fails on warnings, R-144 |
| `nya test [path] [kind\|coverage] [affected] [reference] [mutants] [-target t] [-only s \| -match x] [-seed s] [-replay file] [-input file] [+check]` | run every `#test` and doc example, or the one symbol `-only` names, or those `-match` finds, R-009, and mark what passed, or with `+check` only compare, R-443 |
| `nya fuzz [path] [kind] [-only s]`                          | run property tests coverage guided until a finding or the limit the build program states, R-166 |
| `nya bench [path] [kind] [-only s \| -match x]`             | run `#bench` functions against the last run, R-167                   |
| `nya format [paths] [+check]`                               | format in place, or fail on a difference; `-` formats stdin to stdout |
| `nya fix [path]`                                            | apply every certain edit, R-141                                      |
| `nya query <kind> ...`                                      | answer a question about the checked program, R-340                   |
| `nya eval <expression> -in <file>`                          | evaluate one compile time expression in that file's scope, R-340     |
| `nya doc [symbol] [+html]`                                  | print a symbol's signature, documentation and examples, or write HTML to `out/doc/` |
| `nya explain <code> \| +list`                               | the long explanation of a diagnostic, or every code                  |
| `nya debug [path] [kind] [-target t] [-record file \| -replay file] [-- args]` | debug adapter, breakpoints and probes; run and record every effect, or replay a recording, R-165 |
| `nya crash <report>`                                        | render a crash report's frames and locals from the debug file        |
| `nya bind <header.h> [-name n]`                             | write the `.ni` interface of a C header                              |
| `nya update <package>`                                      | move a git import's submodule to the commit its `@` names now        |
| `nya lsp`                                                   | language server over stdio                                           |
| `nya mcp`                                                   | the query table, check, test and fix over MCP on stdio, R-340        |
| `nya version [+skill]`                                      | print the version and build metadata, or the shipped skill, R-324    |
| `nya query compiler-stats`                                  | the compiler's own counters, R-378                                   |
| `nya develop corpus -lines n -seed s`, hidden               | write a generated benchmark corpus to `out/corpus/`                  |
| `nya develop cc <arguments>`, hidden                        | run the clang `nya` links, as the port oracle does, R-191            |
| `nya-sim -replay <seed>`, behind the `simulation` feature   | replay a simulation of the compiler, Deterministic simulation        |

The words after the path are the build program's, R-440: `kind` is `debug`, `dev`, `release` or `profile`, and it,
`test`, `coverage`, `affected`, `reference` and `mutants` are what the default program knows. A project's own `build.nl`
may know others, `nya build nightly`, and says what each means. What a build is like, its optimization, linking,
strictness, targets to check, seeds, limits and processes, is stated there and has no flag. Every flag follows
`std/cli`'s convention, R-178: `-name value`, `+name` sets a boolean, `-/name value` comments a flag out, and `--`
passes the rest to the program. A flag's name is its field's, underscores kept. Four flags for tools stand on every
command, in each command's own `-help` and not in the short one: `-format human|short|json`, R-336, `-compiler_trace
<file>`, which writes the compiler's own trace, `-compiler_log <level>`, its log level, also `NYA_COMPILER_LOG`, Tracing
under Compiler architecture in `COMPILER_SPEC.md`, and `-compiler_dump <stage>`, which prints a stage's data, R-378;
`nya query compiler-stats` prints its counters. Two hidden flags serve the compiler's own tests, Deterministic
simulation in `COMPILER_SPEC.md`: `-compiler_seed <n>`, which runs the command on the `SimulatedExecutor` from seed `n`
and seeds the fault points from `n`, without it a real platform running on the `ThreadExecutor` and a simulated one on
the `SimulatedExecutor` from the platform's own seed, and `-compiler_fault <probe>` panics at that probe for the crash
funnel test. A third hidden flag, `-compiler_threads <n>`, sets the `ThreadExecutor`'s worker count. It defaults to the
host's thread count, read through `Environment`, up to 255, the most it takes, and `-compiler_threads 1` runs every job
on the calling thread. Under `run`, `watch`, `test` and `debug` a target other than the host runs through its runner,
R-287; `nya run profile` writes `out/profile/`, R-134.

The toolchain and its programs read four kinds of file, all in nya syntax but for the binary form of `.ns`.

| extension | kind          | holds                                                                             |
| :-------- | :------------ | :-------------------------------------------------------------------------------- |
| `.nl`     | nya source    | a scope line, then declarations with their values and bodies                      |
| `.ni`     | nya interface | a foreign or binary library's declarations, `const name: Type;`, R-086            |
| `.nc`     | nya configuration | `const` declarations whose values are nya expressions over one another, R-410 |
| `.ns`     | nya serialization | one value a program wrote, as text or as binary, R-408                        |

A `.ni` never stands beside a `.nl`, R-086: it describes a C library, written by `nya bind`, R-227, or a binary
library the build links, R-013. The SDK and every binary library ship `.ni` files `nya` generates for what they
export, and `nya doc` reads `.nl` and `.ni` alike. `.nc` and `.ns` files are never scopes, and which of the two a file
is follows from who writes it: a person `.nc`, a program `.ns`. `nya format` formats an `.nc` file as source without a
scope line, and an `.ns` file in its text form, whose checksum it verifies before and writes anew after, a `0` staying
`0`; a mismatch leaves the file unchanged, exit 1, and the binary form named as a path is a usage error.

```nya
//! hello.nl, run with `nya run hello.nl`
scope hello;

const io := scope "std/io";

const main := fn() {
    io.println("hello, world");
};
```

- [ ] **R-001** One executable `nya` carries every tool as a subcommand: `build`, `run`, `watch`, `check`, `format`,
      `doc`, `lsp`, `version`, `version +skill`, R-324, and from their phases `test`, `fuzz`, `bench`, `explain`, `fix`,
      `query`, `eval` and `mcp`, R-340, `update`, R-286, and `bind`, `debug`, R-163, R-165, `crash`, R-208, and the
      hidden `develop` that writes the benchmark corpus. The table above is the whole surface, declared once in the
      CLI's own table, from which `-help`, the MCP tools and the skill's command table are generated. Selection is one
      form on every command that runs tests or benchmarks: `-only <symbol>` names one stable symbol, R-025, and, where
      several may run, `-match <text>` takes a substring; a positional test name and `fuzz -entry` do not exist. Flags
      the table joins with `|` are one choice, `-only` and `-match`, `debug`'s `-record` and `-replay`, `explain`'s code
      and `+list`, and giving two of one choice is a usage error, exit 2, R-337. `nya update` takes a package path,
      never a file. After a command that takes a `kind`, the first argument that is no flag of the table is the path
      when it is written as one: it ends in `.nl`, `.ni`, `.nc` or `.ns`, holds a `/` or a `\` or is `.` or `..`, so a
      directory is `game/` or `./game`. Every other argument before `--` that is no flag of the table is the build
      program's, in the order written, R-440, a path that does not stand first among them. These commands take no flag
      for what a build is like: the build program states it. An unknown flag that was once one is told what took its
      place, `-mode release` the word `release`.
- [ ] **R-002** `nya run <path>` builds the program and runs it: on the host in `debug` or `dev` it generates code
      lazily through LLVM's ORC JIT, at the first call into a file its uncompiled functions that `main` reaches, R-014,
      and for any other target or mode it builds the executable ahead of time through LLVM, R-069, and runs that, on
      another target through its runner, R-287. Until P4 brings ORC, `nya run` builds ahead of time in every mode and
      runs the executable, R-069's per-file modules.
- R-003, the compiler as one salsa database, is in `COMPILER_SPEC.md`.
- [ ] **R-004** `nya format` formats source in one fixed style, the way rustfmt formats Rust: four spaces, 120 columns,
      a list broken one item per line with a trailing comma once it does not fit, but for a list whose only line break
      lies in its last item, a block, a function or a lone literal, which keeps its first line and overflows into that
      item, `run(a, fn() {`, a signature at its parameters before its result, a pipeline broken before each `|>`, every
      infix operator spaced on both sides, R-257, a function's `requires` and `limit` on their own lines between the
      signature and the body, and every other clause after what it constrains, R-240, R-067. It formats the tree as
      written, never an expansion, R-272, and reads operator chains with the precedence table of the syntax pass alone,
      R-269, so it runs on a file whose imports do not check. It refuses to write a file whose comments it would lose,
      and leaves a file with a syntax error as it is and names it, exit 1, while the library behind the command formats
      around the error for an editor. Each statement stands on a line of its own, but for the one statement of a block
      that fits its line; a `switch` with more than one arm has each arm on its own line; and of several blank lines one
      is kept. A single blank line, comment placement, the padding inside a name, R-122, and anything else these rules
      do not fix are kept as written, so formatting is idempotent. The style is opinionated and has exactly two
      settings, both stated by the build program, `build.format(builder, .{ columns = 100, skipped = .{ "src/generated"
      } })`: how wide a line may be, 120 without it, and the files and directories the formatter leaves alone, by their
      paths in the project, none without it. A setting stands only for a nitpick such as the line width, never for a
      choice of style, and another one needs a designer's decision. The command line has none: `nya format` takes paths
      or `-`, and `+check`. It reads a file's settings from the build program of the file's project as the language
      server does, `builder.command` being `.check`, R-081, so the command and the editor write the same bytes; a file
      of no project has the default ones. A skipped file is left alone when a path names it too. Where the build program
      has an error, `nya format` reports it, exits 1 and writes nothing under that project, and the server answers with
      no edit beside the diagnostic.
- [ ] **R-005** `nya lsp` serves the language server protocol over stdio with diagnostics on open and change,
      formatting, document symbols, hover, completion, go to definition, references, rename and semantic tokens, each
      of them over the project of the file asked about, R-442, the last for user operators, R-007.
      A rename is never done in part: it edits every use or is refused with the reason, which names the file or the
      place that stops it. Every path is taken where its symbolic links lead. The rename is refused when a file it would
      edit is of another project or outside the document's; when the program has a file it would edit under two paths;
      when a file of the project, or one that has to be looked into for a use, cannot be read; and when a file that is
      not read with the document holds the name and imports a file it would edit, itself or through others. Looked into
      for that are the files whose imports can name it from a directory around it, up to the home directory: those of a
      project there, and in no project those directly in it; and for a file of the toolchain those of `lib/`'s other
      folders. The files in `out/`, `vendor/` and hidden directories, which are no files of the project, are among them,
      `.git/` alone left out. The symbolic links in such a project are followed to the directories they lead to, each
      once, with the project around that one. A rename is refused, and names the link and where it leads, when one of
      them, wherever it stands, leads to a file it would edit or to a directory that holds one at any depth. It is
      refused likewise when a link brings the path of the document, or that of a file it would edit, into a project that
      the file itself is not in. A file that any other link leads to is looked into as one at the link's place, where
      its imports resolve, and where it is one of nya's, the directory it stands in is followed as a linked one is. A
      directory in no project, to which only a link leads, refuses nothing where it cannot be read. No link in the
      project refuses references. The answer never depends on which files are open. What files use without an import,
      R-258, R-268, is not renamed: a public name of `language/core`, of a file it imports or of `std/meta`, and a field
      of any type declared in one of them, which a public function may hand out. A rename writes a short form in full
      where one of the two things it names keeps its name, `.{ width }` as `.{ breadth = width }`, R-117, and `.{ shapes
      }` as `.{ shapes as forms }`, R-212. No second rename makes it short again: the way back to the old name is
      refused where that is still written, or it keeps the long form. A form of a later phase that could hide a use
      refuses references and a rename, and the reason names the file and the place that holds it. Neither answers for a
      text that has changed: an edit or a cancel ends it at any time until its answer is sent, and a client that takes
      `documentChanges` gets with each open document's edits the version they are for.
- [ ] **R-006** `nya doc <symbol>` prints a declaration's signature, `///` comment and examples as text, and `nya doc
      +html` writes one HTML page per module from the `///` comments on exported declarations.
- [ ] **R-007** A tree-sitter grammar, whose queries are R-402's, parses every file under `lib/std/`, `lib/language/`
      and `examples/` without an error node. It knows no precedence groups: an operator chain stays one flat node, as
      the parser keeps it before the fold, R-269, and a form with words and blocks parses by the leading-word rule of
      R-270 as a generic `word {block}` sequence, so a new `std` operator or word pattern needs no grammar change. A
      prefixed literal parses into text and hole nodes by R-195's rule for `{expr}`, `{{` and `}}`, so a hole's content
      is an expression in the same tree, an operator chain as flat as any other. What no rule of a grammar can state
      stands in an external scanner, `scanner.c` beside `grammar.js`: that an operator run ends before `//`, R-257, and
      that a reserved word may follow a block on its line, R-270. User operators are highlighted by the language
      server's semantic tokens, never by the grammar. It also parses every `.nc` file, whose top level takes a `let`
      beside `const`, R-410, and the text form of `.ns`, its first line one token and then one literal, in which the
      bare word `<redacted>` may stand for a value, R-408.
- [ ] **R-402** Neovim gets all of nya's language support from one plugin kept in the toolchain repository,
      `editors/nvim/`, with no other plugin required, on Neovim 0.13, the version PROJECT_SPEC's `[tools]` pins: the
      `nya` filetype for `.nl`, `.ni`, `.nc` and `.ns`, a binary `.ns` left without one, overriding Neovim's own mapping
      of those extensions through `vim.filetype.add`; the R-007 grammar from the repository's own
      `editors/tree-sitter-nya/`, which `:Nya parser` builds with the pinned `tree-sitter generate` and `tree-sitter
      build` into `editors/nvim/parser/nya.so`, since `editors/tree-sitter-nya/src/` is never committed, and registers
      as the `nya` parser with `vim.treesitter.language.add`, offered by a message naming `:Nya parser` when the library
      is missing or older than `grammar.js`; highlight, injection and fold queries, which core Neovim uses, the plugin
      setting `foldexpr` to `v:lua.vim.treesitter.foldexpr()` for `nya` buffers, the injections reaching `asm` blocks,
      as `asm`, and prefixed literals, whose language, `sql`, `html` or `re`, comes from a static list of names, each
      injection showing only where that parser is installed, since the grammar reads no imports; a text object query,
      `textobjects.scm`, which the plugin's own text objects read, `af` for a function with its declaration and `if` for
      its body between its braces, in visual and operator-pending mode, all four in `editors/nvim/queries/nya/`, the one
      copy: `editors/tree-sitter-nya/tree-sitter.json` points its `highlights` at `../nvim/queries/nya/highlights.scm`,
      with no indent or locals query, indentation being `nya format`'s; `nya lsp` started through `vim.lsp.config`,
      semantic tokens on and inlay hints, R-437, on unless `vim.g.nya_hints` is `false`, or a table that switches off
      one kind; format on save as the server's `textDocument/formatting`, never a second run of the CLI; and commands
      over the `nya` CLI, `:Nya build`, `run`, `test`, `check` and `watch`, each on the current buffer's file, whose
      path is its argument, which run with `-format json`, R-336, and fill the quickfix list from its `diagnostic`
      events, `:Nya watch` running as a job that replaces the list at each `watch` event. It loads from a checkout,
      `nvim --cmd "set rtp^=editors/nvim"` or a plugin manager's local directory, so it is developed against the
      compiler it ships with before any machine installs it. A headless test, `nvim --headless`, opens every file under
      `examples/`, `lib/std/` and `lib/language/`, finds no error node, and the diagnostics it receives equal `nya check
      -format json`'s for that file. Installing it on a machine is that machine's configuration, never the toolchain's.
- [ ] **R-010** The compiler stores build metadata (commit, dirty flag, timestamp, mode) in every executable, and
      `nya version` prints its own. No `std` function reads it back: a Rust test reads the section from the ELF and PE
      files.
- [ ] **R-336** Every command writes its output in one of three forms, `-format human|short|json`: `human` on a
      terminal, `short` when stdout is not one, `json` on request. `json` is JSON lines on stdout, every object one
      event under one versioned envelope, `{"nya":1,"event":"test",...}`: `diagnostic`, R-140, `test`, `bench`, `fuzz`,
      `watch`, R-018, `output`, `difference`, `hole`, R-216, `stack`, R-054, `trap`, R-121, `instances`, R-085, `query`,
      R-340, `version`, R-010, `dump`, one item of a stage's data, R-378, and `help`, `-help`'s text, and last exactly
      one `summary` naming the command, `null` when the line names none, its exit code, its counts, its time and the
      trust section of R-341. A usage error, `not supported yet`, an internal error and a failure of the command's own
      run that no source file can carry, its worker threads, its current directory, the `-compiler_trace` file or
      standard output itself, are text on stderr, the `summary` their event. A `difference` event names a file `nya
      format +check` finds unformatted, R-004, and the first place that would change, `file`, `line` and `column`,
      `<file>:<line>:<column>: not formatted` in `short` and `human`. A `trap` event is a trap that ended a program
      under `run`, `test` or `watch`: its `kind`, `message`, `file`, `line`, `column`, its `values`, as an index and a
      length, and its `stack`. A `query` event carries one answer of `nya query`, its `kind` and its `answer`, a kind
      without an event of its own; a `callees` answer of an `@naked` function is an empty list, R-180. A finding of a
      test, a race or a leak, R-297, a deadlock, R-333, or no progress, R-314, is a `finding` object on the failing
      `test` event, `{kind, message, stacks, seed}`, `stacks` holding each thread's frames, so each outcome stays one
      event; `short` writes each finding to stderr as one line `file:line:column: error[<kind>]: <message>` with each
      frame an indented `note:` line, and `human` as `<test symbol>: <kind>` followed by the frames indented in R-242's
      frame form. A `diagnostic` event carries `severity`, `code`, `message`, `spans`, each `{file, byte_start,
      byte_end, line, column, end_line, end_column, text, label, primary}`, `notes`, `edits`, each `{applicability,
      span, text}`, R-141, and `source`; a `watch` event carries `kind`, one of `pending`, `applied`, `rejected`,
      `rerun` and `held`, `revision`, `symbols`, each `{symbol, file, line}`, in source order, those the revision
      patches or would patch, `time_ms`, in milliseconds with microsecond precision, from the save to the patch pending
      on `pending` and waited since on every later event of the revision, `rebuild_ms` on `pending`, from the debounced
      change to the ORC hand-off, `caller` where R-018 names one, and `threads` on `held`, each thread that has not
      reached a safe point by its index in start order, the main thread 0, `null` where a field does not apply, its
      `short` and `human` lines naming each symbol beside its `file:line`, R-352; the `summary` carries `command`,
      `exit_code`, `counts`, `time_ms` and `trust`, and that of a command which can attach, R-351, `database`,
      `"attached"` or `"cold"`, and `stale: true` where an answer comes from a last good tree, R-340. Under `nya test`,
      `nya fuzz` and `nya bench`, `counts` holds `passed` and `failed`, the tests, inputs or benches that passed and
      failed, beside any key a command adds. A `test` event carries `symbol`, `file`, `line`, `column`,
      `outcome`, one of `passed`, `failed` and `missing`, `regression`, whether a test with a mark failed, R-443,
      `finding` and `repro`. The program's own output under `run`, `watch` and `test` is an `output`
      event with its stream and test, never interleaved raw. `short` is one line per event, `file:line:column:
      severity[code]: message`, the frame form of R-242, with secondary spans as indented `note:` lines, `
      file:line:column: note: label`, and each help as an indented `help:` line; an `output` event is the program's
      bytes as it wrote them, on the stream it wrote them to, under `short` and `human`, where nya's next line on a
      stream the program left inside a line starts a new one, and under `json` its text, a byte that is not UTF-8 as
      U+FFFD. The bytes come as the program writes them, not at its end, under `run` the program reads `nya`'s own
      standard input, and a stream whose reader is gone, or that takes no more, is closed to the program too, so a
      prompt and a pipe work as they do without `nya`. Under `run`, `short` and `human` a stream of `nya`'s that is a
      terminal is the program's own, so it sees the terminal, its size and its colours, and nya's next line there
      starts a new one whether the program left one open or not. `nya test` says of a test that has run for 10 s, and
      again each time that time has doubled, `<test symbol>: still running after <time>`, on standard error in every
      format and never on stdout, since it is no event and no result. Events from parallel tests are written as each
      finishes, and the summary lists failures sorted by symbol, so two runs compare. Colour in `human` follows
      `NO_COLOR` and `FORCE_COLOR` as a program's does, R-317. A flag written with two dashes, `--format`, is a usage
      error whose hint names `-format`. One module renders the three forms from one schema, and a CLI test checks every
      event kind against it.
- [ ] **R-337** Every command exits with one of five codes: 0 on success; 1 when the program is wrong, an error
      diagnostic, a warning `nya check` was told to fail on, R-144, a failed or missing test, R-443, a surviving mutant,
      R-323, a bench regression, a fuzz finding or a format difference; 2 on a usage error, an unknown flag, a bad path,
      a word the build program does not know, R-440, a target pair that does not exist or a `nya fuzz` without a limit
      off a terminal, two flags of one choice, R-001, a single-file program or a directory without a `build.nl` asking
      for what only `build.nl` states, R-288, R-440, or a `-only` or `-match` naming no test, R-009, R-443; 3 when the
      environment fails, a missing runner or tool, a tool that dies, a file or an output that does not write, an
      unreachable host or a refused credential; and 4 on an internal error, a compiler crash or memory the machine
      refuses, with its report under `out/crash/compiler/`. In the language server either ends that check alone; `nya
      lsp` itself exits 0 after `shutdown` and 1 when its client leaves without it, as the protocol asks. A missing
      runner is one error diagnostic naming the target and the runner it needs, and exits 3, while `nya build` for that
      target, which needs no runner, still writes `out/bin/`, R-287. A linker that refused the program's objects, a
      `@c_import` no library defines, is the program's error and exits 1, and one that failed over anything else exits
      3. A program under `nya run` that a signal ended has no code of its own: it is one error diagnostic and exits 1,
      or 3 when a write of its output had failed, which closes the program's stream. `nya run` ends when the program
      does and waits for no process that the program left running: the streams that one still holds are closed, so its
      next write there ends it with `SIGPIPE` or fails, but for a terminal, which it keeps as it would without `nya`. A
      declared command that has not landed exits 2 with `not supported yet`, Failure modes in `COMPILER_SPEC.md`. These
      are `nya`'s own outcomes: `nya run` and `nya watch` exit with the program's own code, which for a `std/cli`
      program is one of R-242's, so a usage error is 2 from `nya` and 64 from a program.
- [ ] **R-340** `nya query <kind>` answers from the queries the language server uses, warm when a server or `nya watch`
      runs, R-351, in the forms of R-336, every symbol written as its stable symbol, R-025: `type -at
      <file:line:column>`, the checked type, its span and the overload chosen; `definition -at <location>`, through
      expansions, R-273; `references <symbol>`; `callers <symbol>` and `callees <symbol>`, the exact call graph of R-053
      with registry and `$` edges marked; `tests <symbol>`, the tests whose call graph reaches it, R-009; `symbols
      <pattern>`, the symbols whose name without its signature, its scope written or left out, is the pattern, `*` in it
      standing for any run of characters; `layout <type>`, size, alignment, each field's offset, the niches, R-330, and
      each type parameter's variance, R-279; `data <file>`, a binary `.ns` file's dump, or with `-type <symbol>` how its
      schema differs from that type's, a text one giving its first line and any failure to read it as that type, all by
      `std/serde` in the interpreter, R-409; `effects <symbol or module>`, the effect tables and platform modules it
      reaches and its grant, R-130; `context [symbol]`, the context fields each function and its callees read and write,
      R-200; `tagged <Tag>`, R-175; `expand -at <location>`, R-272; `instances [symbol]`, R-085; `holes [path]`, R-216,
      and `compiler-stats`, the compiler's own counters, R-378. `symbols '<Type>.*'` lists every attachment of a type,
      each attachment being a symbol, R-222. A query on a file that does not parse answers from its last tree that did,
      flagged `stale`. `nya eval '<expression>' -in <file>` evaluates one compile time expression in that file's scope
      and prints the value through reflection, under the build's budgets and carrying out no request, R-081; an
      expression that cannot run at compile time gives R-077's error. `nya mcp` serves the same table, with check, test
      and fix, over MCP on stdio only.

### Programs and build.nl

A program is one file or a directory driven by its metaprogram `build.nl`, run by `nya build`. `build.nl` is ordinary
compile time code with the same entry name as every program. It reads the words of the command line and states what they
mean, the executables, their grants, their C sources and their options as data, and every file or process it wants is a
request `nya build` carries out after it returns, R-078. A build reads `.nl` source, `.ni` interfaces and, through
`file.embed`, `.nc` and `.ns` files, and writes executables, libraries with their `.ni`, and `.ns` data under `out/`.
`build.write_data(builder, path, value)` writes any value `serde.ns_write` takes with `secrets` left out, a type that
holds a secret being a compile error, in the text form, so generated data compares line by line.

```nya
//! build.nl
scope build;

const .{ build } := scope "std";

const main := fn(builder: *mut build.Builder) {
    build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    build.grant(builder, "src/main.nl", .{ "std/file", "c/sdl" });
    build.grant(builder, "src/simulation", .{});
};
```

A project with a word of its own reads the line itself, and says what the word means:

```nya
//! build.nl
scope build;

const .{ build, cli, time } := scope "std";
const command_line := scope "std/build/command_line";

const Kind := enum u8 { debug; release; nightly; };

const Words := struct {
    #cli.Positional
    kind: Kind = .debug;
};

const main := fn(builder: *mut build.Builder) {
    switch command_line.parse(builder, Words).kind {
        case .debug: {};
        case .release: build.settings(builder, .{ mode = .some(.release) });
        case .nightly: {
            build.test(builder, .{ seeds = .some(10000), timeout = .some(time.seconds(600)) });
            build.fuzz(builder, .{ duration = .some(time.seconds(3600)) });
            build.check(builder, .{ warnings = .failed, targets = build.TARGETS });
        };
    }
    build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    build.grant_all(builder);
};
```

A directory without a `build.nl` is built by the one `std` ships, R-440:

```nya
//! lib/std/build/default.nl, its `line_read` shortened to the words of `nya build`
scope default;

const build := scope "std/build";
const cli := scope "std/cli";
const command_line := scope "std/build/command_line";
const time := scope "std/time";

const Kind := enum u8 { debug; dev; release; profile; };

const Words := struct {
    #cli.Positional
    kind: ?Kind = .none;
};

pub const main := fn(builder: *mut build.Builder) {
    line_read(builder);
    build.format(builder, .{ columns = 120, skipped = .{} });
    build.fuzz(builder, .{ duration = .some(time.seconds(60)) });
    build.add_executable(builder, .{ name = builder.project, root = "src/main.nl" });
    build.grant_all(builder);
};

pub const line_read := fn(builder: *mut build.Builder) {
    let .some(kind) := command_line.parse(builder, Words).kind else {
        return;
    };
    switch kind {
        case .debug: build.settings(builder, .{ mode = .some(.debug) });
        case .dev: build.settings(builder, .{ mode = .some(.dev) });
        case .release: {
            build.settings(builder, .{ mode = .some(.release) });
            build.check(builder, .{ warnings = .failed });
        };
        case .profile: build.settings(builder, .{ mode = .some(.profile) });
    }
};
```

- [ ] **R-008** A program is either one file, `nya run hello.nl`, or a directory with `build.nl`, which `nya build` runs
      at compile time; without one R-440 says what runs. `build.nl` opens with its scope line, `scope build;`, R-238.
      The entry point of `build.nl` is `const main := fn(builder: *mut build.Builder) { ... };`, the same name as every
      program's entry. A single file builds for every target but `none`, whose entry and memory layout only `build.nl`
      states, R-181, R-288. `nya check` of a file never requires `main`, since a library file has none: a missing `main`
      is an error of `build` and `run`, so an empty file checks to `N0001` alone, at `1:1`, R-145. The build program
      owns the command line after the command and the path, R-001. `builder.command` is the command, `builder.words`
      what the line gives the program, and `command_line.parse(builder, T)` of `std/build/command_line` reads them into
      a struct as `cli.parse` does, R-178, a word or flag `T` has no place for being a usage error, exit 2, that lists
      what `T` takes; `build.usage_fail(message)` ends the build with one of its own. Words no code read are a usage
      error too, so none is silently ignored, and `default.line_read(builder)` of `std/build/default` gives a program
      the default words. What a build is like is stated by typed calls, each field with a default, a later call keeping
      what it leaves out of an earlier one of `build.settings`, `build.check` and `build.test`, so a word's meaning and
      the program's own statements stand together in either order: `build.settings`, the mode, the target where the line
      has no `-target`, the optimization and ThinLTO, R-134; `build.check`, whether a warning fails `nya check`, R-144,
      and the pairs it checks, R-081; `build.test`, the selection, seeds, timeout, processes, reference mode and mutants
      of `nya test`, R-009; `build.fuzz`, its limit, R-166; `build.watch`, whether the affected tests rerun;
      `build.bench`, R-167; and `build.format`, R-004.
- [ ] **R-440** `nya build`, `nya run`, `nya watch` and `nya debug` of a directory without a `build.nl` run the `main`
      of `lib/std/build/default.nl`, an ordinary `build.nl` that ships in `std`. Its words are the kinds `debug`, `dev`,
      `release` and `profile`, each the mode of its name, R-134, `release` failing `nya check` on a warning, R-144; `nya
      test` also takes `coverage`, a kind, and `affected`, `reference` and `mutants`, R-009, and `nya watch` also
      `test`. A line names at most one kind, without one the command's own mode holds, and any other word is a usage
      error, exit 2, that lists these. It states a limit of 60 s for `nya fuzz`, R-166. It adds one executable with the
      root `src/main.nl`, named `builder.project`, the last segment of the project directory's absolute path, so `nya
      build .` has a name, and `build.grant_all(builder)` grants the project's own modules, every one outside `vendor/`,
      what a single-file program is granted, R-132; a vendored package is granted nothing by it. A directory with
      neither a `build.nl` nor a `src/main.nl` is a usage error of these four, exit 2, R-337, naming both files, and so
      is the target `none`, whose layout only a `build.nl` of the project states, R-288. Every other command needs no
      executable: it runs the default program, `builder.command` being `.check` where it is none of the commands that
      take words, for its settings and grants alone, and over such a directory takes the `.nl` files below it, `vendor/`
      and `out/` left out, by the walk of R-442, under the same grants, so what `nya check` accepts no build refuses for
      a grant. Copied to the project's root as `build.nl` with its scope line changed to `scope build;`, the file builds
      the same executable. A single file is built without it, by the same words and defaults held in the compiler: a
      program of one file and a directory holding that file as `src/main.nl` give the same diagnostics, the same plan
      and the same executable, but for the program's name and the paths in each.
- [ ] **R-442** A file's project is the nearest directory, its own or one above it, that holds a file `build.nl`;
      without one the file stands alone. A folder of the toolchain's `lib/` is a project by its place, R-021, since
      `std/build` is a module and no build program. The way up is the one from inside the directory: above a symbolic
      link stands the parent of the directory it leads to, as after a `..` in a path. The project's directory is the
      project root of R-021, so a file in `src/world/` resolves its imports from there whichever command names it. A
      file that stands alone is a program of its own: the file, what its imports reach and the toolchain's `lib/`. Its
      imports resolve from its own directory, so `scope "helper"` written in it names the `helper.nl` beside it, but no
      answer offers, lists or searches a file that its imports do not reach. A project's files are the `.nl` files below
      its root, but for those of a project below it, those in `out/` and `vendor/`, and hidden entries and symbolic
      links; a directory scope of R-021 leaves a project below it out too. Asked for the uses of a name in a file in
      `out/`, `vendor/` or a hidden directory, the language server also reads the files below that entry, and of a file
      reached through a link it says so and answers nothing, since the project's files name that file by its other path.
      References list the uses in the project, whatever other files are open, and refuse, naming it, while a file of the
      project cannot be read. A pipe is no file of a project. The same function finds the project for `nya check`, `nya
      query` and `nya lsp`, and a client's workspace folder has no part in it. A query of the whole program, R-340,
      reads the project of the current directory, and outside any the files below that directory that are of no project.
      `nya format` of a directory formats what is below it, the projects there too.
- [ ] **R-307** Only the root project's `build.nl` runs, or without one the default of R-440. A vendored package's
      `build.nl` never runs on its own: its functions run only where the root `build.nl` calls them, and every `Builder`
      request carries the package its code came from. A request from a vendored package to run a process, or to write
      outside its own directory under `out/`, needs a grant in the root `build.nl`, `build.grant_requests(builder,
      "github.com/someone/engine", .{ .run })`, and without one is an error naming the package and the request. A grant
      counts only where the root project's own code calls `build.grant_requests`: a call from a vendored package's
      function is an error naming the package. Without a grant a vendored package writes only below
      `out/generated/<package>/`, never into `out/cache/`, `out/bin/` or another package's directory, which `nya` and
      the build trust. The requests are `build.Request`, `.run`, `.write` and `.native_macros`:
      `build.request_run(builder, .{ "program", "argument" })` asks to run a process by its argument vector, R-317,
      returns nothing and runs it after `main` returns, and `.write` covers any write outside that directory; a grant
      names the kinds it allows. `.native_macros` lets the package's macros run as native code, R-274.

### The build's message loop

`build.nl` watches each executable's build through a message loop, as Jai's metaprogram does, R-260. The loop observes
the compilation and answers with data: diagnostics, files to write, processes to run. It never changes the program being
built, R-074, so the editor and the build compute the same program. Messages arrive in one order fixed by the source, so
a parallel build, a cached build and a replayed one see the same stream.

```nya
//! build.nl
scope build;

const .{ build, list, meta, text } := scope "std";

const System := struct { phase: String; };

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    build.grant(builder, "src/game", .{ "std/file", "std/thread" });
    build.grant(builder, "src/simulation", .{});
    let mut phases := list.DynamicArray(String).create(meta.arena());
    let wanted := build.Subscription.{ kinds = .{ .file, .declaration, .checked, .linked }, tags = .{ System } };
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .file(file): {
                if text.ends_with(file.path, "_editor.nl") and builder.mode == .release {
                    build.report(builder, meta.Diagnostic.error(file.span, "editor code in a release build"));
                }
            };
            case .declaration(declaration): {
                if let .some(system) := meta.tag_find(declaration, System) {
                    _ = phases.push(system.phase);
                }
            };
            case .checked: build.write_data(builder, "out/gen/phases.ns", phases.items);
            case .linked(artifact): build.copy_file(builder, artifact.path, "dist/game");
            case _: {};
        }
    }
};
```

### Build modes

A mode fixes the backend and the instrumentation of one build and gives its optimization. The source is the same in
every mode, R-197; only what the compiler adds around it changes.

| mode       | backend and optimization | spans | instrumentation                                                     |
| :--------- | :----------------------- | :---- | :------------------------------------------------------------------ |
| `debug`    | LLVM `-O0`, per file; TPDE on Linux once its trial passes, R-294 | yes   | measuring, hot reload, AddressSanitizer                             |
| `dev`      | LLVM `-O1`, per file     | yes   | measuring, hot reload                                               |
| `release`  | LLVM `-O2`, ThinLTO, on `wasm64-web` without it, R-069 | no | names, line tables and frame pointers for stack traces |
| `bench`    | LLVM `-O2`, ThinLTO      | no    | as `release`                                                        |
| `profile`  | LLVM `-O2`, ThinLTO      | yes   | measuring                                                           |
| `test`     | LLVM `-O1`               | yes   | measuring, race detector, AddressSanitizer                          |
| `fuzz`     | LLVM `-O1`               | no    | edge counters, comparison operands, race detector, AddressSanitizer |
| `coverage` | LLVM `-O0`               | no    | line counters                                                       |

Under LLVM `debug` selects instructions fast: FastISel on `x86_64`, `aarch64` and `wasm64`, SelectionDAG on `riscv64`,
and GlobalISel nowhere, R-294. Under `nya run` on the host, `debug` and `dev` generate through ORC instead, a file's
uncompiled functions at the first call into it, R-014. Every mode but `release` and `bench` keeps the locals of R-162 in
the executable, as DWARF in the ELF on `none` and in wasm custom sections on `wasm64-web`; those two write them to the
separate debug file of R-208.

```nya
// A span of its own inside a function; `@trace(false)` would leave a hot leaf out.
const distance_total := fn(positions: Slice(*f32x2)) -> f32 {
    let mut total: f32 = 0;
    @trace("sum") {
        for position in positions {
            total += math.sqrt(position.x * position.x + position.y * position.y);
        }
    }
    return total;
};
```

- [ ] **R-134** The build modes are `debug`, `dev`, `release`, `test`, `bench`, `fuzz`, `coverage` and `profile`. Every
      function is a trace span in `debug`, `dev`, `test` and `profile`: the compiler wraps entry and exit of each
      function it does not inline in `context.profiler`, which counts calls, own and total time from its tick counter,
      `context.profiler.now()`, a `u64` of the CPU's cycle or tick count, distinct from the monotonic
      `context.clock.elapsed()`, and bytes allocated, R-259. `context.profiler.spans()` walks the spans so far, each a
      `profile.Span` of `name: String`, `calls: u64`, `own_ns: u64` and `total_ns: u64`. `@trace("name") { ... }` makes
      a block its own span and `@trace(false)` leaves a function out. `@trace("serde.read", .{ bytes = source.count })`,
      before a block or a function, gives the span fields, of the form and number of a log record's, R-265, evaluated
      once on entry and only where the build records spans, so an effect in one is an error, as in a clause, R-240;
      before a function they read its parameters. The trace holds them with the span, a `#secret` one as `<redacted>`. A
      function's span is named by its stable symbol, R-025, `main.square(u64) -> u64`, unique across overloads, and an
      `@trace("sum")` block's by its string. `profile` writes its Perfetto trace and flame graph as
      `out/profile/<executable>.perfetto-trace` and `out/profile/<executable>.svg`, R-259. A build the program gives no
      mode, R-008, is in `debug` for `build`, `run`, `watch`, `debug` and `check`, the lazy ORC path of R-002 and R-014
      under `nya run`, and in its own mode for `test`, `fuzz` and `bench`. `fuzz` adds edge counters and comparison
      operands, `coverage` line counters. Function names, line tables and frame pointers stay in release builds for the
      stack traces of R-242. Each mode fixes its backend and instrumentation, R-069, and has an optimization and a use
      of ThinLTO, which `build.settings(builder, .{ optimization, link_time })` replaces, `.off`, `.basic` and `.full`
      being `-O0`, `-O1` and `-O2`. A kind on the command line is a word of the build program, not a mode: the default
      program's have the modes' names, and `test`, `bench` and `fuzz` are the modes of those commands, which a program
      of its own may state for another. Every mode's CPU code goes through LLVM IR, and shaders are SPIR-V in every
      mode, R-090. `debug` is LLVM's `-O0` with fast instruction selection, or TPDE on Linux once its trial passes,
      R-294, and `dev` `-O1`, both one module per file ahead of time and, under `nya run`, one per file at its first
      call through ORC, R-069. `release` is `-O2` with ThinLTO, `bench` the same, and `profile` the same with spans.
      `test` and `fuzz` are `-O1`, `fuzz` with its counters, and `coverage` `-O0` with line counters, all three over
      codegen units with no ThinLTO. The measuring builds of R-259, which hand every allocation its call site, are
      `debug`, `dev`, `test` and `profile`.

### Targets and linking

Every v1 target builds from every host with `nya` alone. `nya` links through its own lld and compiles C through its own
clang against headers it ships, as `zig cc` does. The result needs nothing the operating system does not ship, a
program that uses Steam excepted, R-405. The C libraries most programs reach for come with `nya`, prebuilt and bound,
R-403.

| os      | container                         | imports                                       | C headers shipped        |
| :------ | :-------------------------------- | :-------------------------------------------- | :----------------------- |
| linux   | static ELF over raw system calls  | none, or static musl for C that needs it      | musl                     |
| linux   | dynamic ELF: SDL, raylib, R-233   | glibc; loads Vulkan, OpenGL, Wayland or X11   | glibc stubs, a floor     |
| windows | PE                                | `kernel32.dll`, and what a C library names    | mingw-w64                |
| android | ELF, PIE or shared library        | `libc.so` and the NDK libraries of R-011      | bionic, NDK              |
| none    | ELF, layout from `build.nl`       | nothing                                       | none, freestanding       |
| web     | wasm64 module, lld's wasm linker  | JavaScript functions the page provides        | none, freestanding       |

```nya
// One source for every architecture: the branch for another target is checked, then dropped.
const cycles_read := fn() -> u64 {
    return switch build.target.arch {
        case .x86_64: {
            let (low, high) := asm(.x86_64)[out low: u32 = eax, out high: u32 = edx] { "rdtsc" };
            let high_wide: u64 = high;
            (high_wide << 32) | low
        };
        case .aarch64: asm(.aarch64)[out ticks: u64 = x0] { "mrs x0, cntvct_el0" };
        case _: context.profiler.now();
    };
};
```

- [ ] **R-011** `nya` links the executable itself through its built-in lld, with no system linker, and it depends on
      nothing the operating system does not ship. Linux gets a fully static ELF over raw system calls, unless the
      program links C that needs a C library, which gets the shipped musl statically, R-013, or reaches a window or the
      GPU through a shipped library that has no musl archive, `sdl`, its companions and `raylib`, R-403, or names a
      library through `build.link_optional`, R-233: then it is a dynamic ELF that links glibc dynamically and loads the
      Vulkan loader, OpenGL and Wayland or X11 libraries at run time, since GPU drivers exist only as shared libraries.
      `nya` ships glibc's headers and, as `zig cc` does, one symbol database listing every glibc version's symbols, from
      which the link writes a stub `libc.so` for the floor version `build.nl` states, `build.glibc_floor`; its default
      is the oldest glibc of the supported distributions, stated as a number when P8 starts. The executable runs on
      every distribution with that version or newer, and C compiled for that build uses those headers. A tool in the
      toolchain repository regenerates the database. Windows gets a PE importing only system DLLs, `kernel32.dll` and
      those the `SOURCE` of a linked C library names, R-404, `user32.dll` for SDL among them, the Vulkan loader being
      opened at run time; every executable carries the manifest of R-301. Every ELF target but `android`, whose pages
      are 16 KB, R-300, links for its architecture's largest page size, so an `aarch64` Linux executable runs on a 64
      KB-page kernel. Android gets a position independent ELF linked dynamically against the NDK's system libraries,
      `libc.so`, `libm.so`, `libdl.so` and `liblog.so`, and with raylib those its `SOURCE` names, `libandroid.so`,
      `libEGL.so`, `libGLESv2.so` and `libOpenSLES.so`, whose stubs `nya` ships. A program with a window is a shared
      library the platform's activity loads, R-300. `none` gets an ELF laid out by `build.nl`, R-181, importing nothing.
      `wasm64-web` gets a wasm64 module, linked by lld's wasm linker, importing only the JavaScript functions its page
      provides, R-285. Whether a Linux program needs the window and GPU libraries is read from the exact call graph,
      R-053, reaching a function of one of them, never from its grants, and an optional library from `build.nl`, so a
      single-file program, granted every platform module and shipped library, R-132, stays a static ELF until it opens a
      window.
- [ ] **R-012** `-target <arch>-<os>` builds, from any host with nothing installed beyond `nya`, for the pairs the
      platforms exist for: `linux` and `none`, R-180, on `x86_64`, `aarch64` and `riscv64`; `android` on `aarch64`,
      `x86_64` and `riscv64`; `windows` on `x86_64` and `aarch64`; `wasm64-web`, R-285; and, the first with 32-bit
      pointers, `riscv32-none`, for microcontrollers such as the ESP32-C3. Any other pair is an error naming the valid
      ones; `macos` is out of scope, What v1 holds, and is such an error. Before P8 a build for a target other than
      `x86_64` Linux writes its objects and then ends in `not supported yet: P8`, exit 2, since nothing links them, and
      one for a target with 32-bit pointers, whose code nothing generates yet, ends so before it writes any; `nya check`
      takes such a target as any other.
      A pointer is 4 or 8 bytes, the target's, and so is what holds one: a `?*T`, a `c_fn` and each half of a function
      value, R-053. A `.count` and an index are `u32` where a pointer is 4 bytes and in shader code, R-091, and `u64`
      everywhere else; `language/core` names that type `meta.Count`, which is `u32` or `u64` itself and never a third
      type, so a program that puts a `u64` in a count is an error on a target with 32-bit pointers, and one that reads a
      count into a `u64` widens it, R-031. `meta.count_of(value)` makes a count of a `u64`: it traps with kind
      `overflow` where the target's count does not hold the value, and is the value itself where a count is a `u64`. An
      index operator takes any integer type, R-278, and compares it before it narrows it, so an index past 2^32 traps
      with kind `bounds`. `meta.size_of`, `meta.align_of` and a parameter `count: u64` of a type stay `u64` on every
      target. Every target is little-endian, and an integer or a float is aligned to its size, but for a target whose C
      aligns one below that, as `x86` Linux aligns 8 bytes to 4 within a struct, where nya does as C, R-330. A layout's
      bytes are therefore the same on every target whose pointers and alignments are the same, and never assumed to be
      the host's.
- [ ] **R-013** `build.nl` names C sources and static C archives, and the linker pulls the objects `@c_import` needs
      from them, each a field of the executable's options, R-008, `.{ name = "game", root = "src/main.nl", c_sources =
      .{ "c/sqlite3.c" }, c_archives = .{ "lib/libbox2d.a" } }`. `nya` compiles C through the clang it links beside
      LLVM, against the headers it ships: musl for a static Linux build, the glibc stubs of R-011 for a dynamic one,
      mingw-w64 for Windows and bionic for Android, as `zig cc` does, while C for `none` and `wasm64-web` compiles
      freestanding, with no C library headers, so a project's own C builds from source for every target on every host
      with nothing installed, as far as it needs no C library on the last two. The C libraries of R-403 come prebuilt,
      so no program names their sources. A single-file program has no C sources, so its `@c_import`s are limited to
      what the platform layer links and to the shipped libraries, R-403. The embedded clang compiles every C source with
      `-ffp-contract=off` and never `-ffast-math`, so C floats follow R-042 as nya's do, and with
      `-fno-omit-frame-pointer` and `-mno-omit-leaf-frame-pointer`, so a stack trace walks through C, R-242, and the C
      libraries, compiler-rt's builtins among them, R-305, record their upstream version and licence, R-302.
- [ ] **R-285** `-target wasm64-web` builds a WebAssembly module with 64-bit memory, so a pointer, a `.count` and an
      index stay `u64` as R-012 says, linked by lld's wasm linker. The browser is its platform: the module imports
      JavaScript functions, which `std/os/web` reaches, and `nya` writes the HTML page and the JavaScript glue beside
      the module, R-288. Threads are web workers over one shared memory, so `std/thread` works as on every target; the
      page needs cross-origin isolation, the `Cross-Origin-Opener-Policy: same-origin` and
      `Cross-Origin-Embedder-Policy: require-corp` headers, which the runner's server sends, R-287, and which a site
      serving the page must send too, or the page refuses to start with an error naming them. The GPU is WebGPU, and
      `@shader` entries translate to WGSL, R-094; what drives it, the canvas and sound are the engine's, P12, R-130. The
      platform modules on web are `std/clock`, `std/entropy`, `std/thread`, `std/net`, fetch and WebSocket, `std/file`,
      the origin-private file system, `std/terminal`, writing standard output and error to the browser console, whose
      lines the headless runner relays as `output` events, R-287, and `std/web`, the DOM and page storage, R-130.
      `std/process` and `std/jit` do not exist on web, so granting either to a `wasm64-web` executable is a compile
      error. The target has a stated price: it runs in Chromium and Firefox, and Safari is not a target until it ships
      memory64; memory64's bounds checks cost 10% to over 100% in loads and stores against memory32, which
      `benches/runtime_release` measures on the bench corpus against native and records without a gate. The executable's
      option `web = .{ threads = false }`, `build.add_executable(builder, .{ name = "game", root = "src/main.nl", web =
      .{ threads = false } })`, links without shared memory for a host that cannot send the two headers, and there
      `std/thread` reports one hardware thread. Asynchronous browser calls, fetch and storage, go through JSPI in
      `std/os/web`, and from P12 the engine's `requestAdapter` through the same, never through Asyncify. A trap is
      `unreachable` after the crash funnel's JavaScript import has recorded its report, R-208, so no wasm exception
      handling is emitted. `@naked`, R-180, and `asm(.wasm64)`, R-241, are errors on this target.
- [ ] **R-287** `nya run`, `nya watch`, `nya test` and `nya debug` start a target other than the host through a runner
      per target: `qemu-user` for Linux on another architecture, `qemu-system` for `none`, Wine for Windows on a Linux
      host, `adb` for an Android device or emulator, and a headless browser for `wasm64-web`, the page served by `nya`
      with the headers of R-285. A runner is a program on the host that `nya` finds and never ships, so building needs
      none; a missing runner, or a pair no runner covers, is an error naming the target and what it needs. Hot reload
      patches code where the target allows writable-then-executable memory, every os but `none` and `web`: the agent of
      `std/hot`, R-018, is reached over an owner-only socket that checks a token, R-353, on the host, under `qemu-user`
      and under Wine, and on Android over a TCP port bound to the device's localhost that `adb forward` maps, checking
      the same token. On `none` and `wasm64-web`, `nya watch` rebuilds and restarts the program on each save, and
      `context.state` carries over by R-029's field-by-field rule, handed out at the last `hot.safe_point()` and back at
      the new start. `nya debug` reaches the program through the agent where it patches, through QEMU's gdb stub on
      `none`, and through the browser's debugging protocol on `wasm64-web`, R-163. A `#traps` test, R-207, on `none` or
      `wasm64-web`, where it has no process of its own, ends that run, and the runner starts the program again for the
      next test.
- [ ] **R-288** `out/bin/` holds each target's output under the executable's name, the name `build.nl` gives it or,
      for a single-file program, its root file's stem, `main.nl` building `out/bin/main`: the executable on `linux`,
      `out/bin/game`, and on `windows` with `.exe`, `out/bin/game.exe`; on `android` an `.apk` holding the shared
      library, signed with a debug key `nya` generates under `out/keys/`, or with the release key `build.nl` names; on
      `none` the ELF image, R-181; and on `wasm64-web` one directory per executable holding `index.html`, the `.js`
      loader and the `.wasm` module, `out/bin/game/index.html`, `out/bin/game/game.js` and `out/bin/game/game.wasm`, so
      two web executables never share an `index.html`, R-285. Beside it stand `<name>.licenses.txt`, R-404, and the
      library of a developer's own SDK, R-405, which an `.apk` holds inside. The entry on `none` is the symbol
      `build.nl` names, R-181, so a single-file program or a directory without a `build.nl`, R-440, cannot target
      `none`, and trying is a usage error, exit 2, R-337, decided from the command line and the path's kind before any
      source is read: its message, on standard error with no `diagnostic` event, names the missing `build.nl`. On
      `wasm64-web` the root is the module's exported start function, which the loader calls once the page has loaded.
- [ ] **R-300** An Android program is one form, a `NativeActivity` with `android:hasCode="false"`, so no Java and no
      dex. `std/build` writes the binary XML manifest itself from a typed manifest struct with the platform's fixed
      public attribute ids, aligns every stored `.so` entry to 16 KB, then the toolchain signs the `.apk` with APK
      Signature Schemes v2 and v3, in its own Rust, since any change to the zip after signing invalidates it, R-288.
      Android code links with 16 KB pages, `-z max-page-size=16384`, as Google Play requires. One minimum API level is
      pinned, and the NDK stubs ship for that level only.
- [ ] **R-301** Every Windows executable `nya` writes, `nya` itself included, carries a manifest declaring
      `longPathAware`, the UTF-8 active code page and per-monitor DPI awareness, embedded as a resource object `nya`
      writes without `rc.exe`. `nya` opens every path through an absolute `\\?\` path, so it never depends on the
      registry's long path setting or the 260-character limit.
- [ ] **R-302** Every header, stub and library set under the toolchain repository's `vendor/` records its upstream
      version and licence in `vendor/<name>/SOURCE`, and a check of the toolchain's own tests refuses a vendor
      directory without one, R-011, R-013. The `SOURCE` of a C library `nya` ships holds more, R-404.
- [ ] **R-403** `nya` ships C libraries ready to use, each as a binding, a scope under its own name, and as a prebuilt
      static archive per target: Box2D, Box3D, curl, SDL3 with SDL_image, SDL_mixer and SDL_ttf, SQLite with sqlean,
      sqlite-vec and SQLCipher, ufbx, Lua and raylib; with them, where one of these or `std/crypto` needs them,
      Monocypher, LibTomCrypt, LibTomMath and lz4. LibTomMath holds the big numbers LibTomCrypt computes RSA and
      elliptic curves with, and has no binding of its own. Nothing of Steam's ships, R-405. A binding is raw: the
      library's own functions, types and constants as `nya bind` writes them, R-227, R-304, checked in, and never a
      wrapper. Which library exists on which target is the table below, and a call that reaches one where it does not,
      R-053, is a compile error at the call naming the targets it has, so a program for several targets keeps one import
      and calls it behind `build.target`, R-197. The import reads `scope "sdl"`, one binding per library in the
      toolchain's `lib/bindings/`, its files per target, R-304, being one scope: `box2d`, `box3d`, `curl`, `lua`,
      `luajit`, `lz4`, `monocypher`, `raylib`, `sdl`, `sdl_image`, `sdl_mixer`, `sdl_ttf`, `sqlite`, which holds the
      entry points of sqlean and sqlite-vec too, `tomcrypt` and `ufbx`, each upstream's own name in the form of R-306.
      The compiler holds no list of them: what lies in `lib/bindings/` is a scope, and a project's own scope of that
      name is a second one, R-021's error. So a library added in a later release stops a project whose root holds that
      name until the project renames its own, which is a breaking change as R-293 means it from v1 on. A program holds
      only what it uses. The link takes a library's archive, and those it depends on, only when the exact call graph,
      R-053, reaches one of its functions from the program's entry, so an unused import and a function that is never
      called cost nothing and add no notice, R-404, and `--gc-sections` drops what no call reaches, each archive built
      with a section per function and per object. A shipped library always links statically into the executable, never
      as a shared library beside it. This is about the libraries `nya` ships: what the operating system or its GPU
      driver provides, the C library of a Linux program with a window, the Vulkan loader, the desktop's libraries and
      Windows' DLLs, stays its own and is linked or loaded at run time, R-011, and a library a program loads when
      present is the developer's, R-233, R-405. Two shipped libraries that define one symbol cannot stand in one
      program, an error naming both libraries and the symbol, never the linker's. Within one archive no two objects
      define one symbol, R-404. Known pairs: raylib with SDL_image, `qoi_decode` and `qoi_encode`, and with SDL_mixer,
      `drmp3_*`, `drflac_*` and `stb_vorbis_*`; `lua` with `luajit`, 115 names. raylib and `sdl` stand in one program.
- [ ] **R-404** A shipped library's truth is its source, pinned under the toolchain repository's `vendor/<name>/`. Its
      `SOURCE` holds the upstream address, the exact commit, the licence as an SPDX expression with the side taken of an
      `OR`, the licence of every bundled part that is compiled in, the source files and defines per target, every patch
      beside its reason, the archives and system libraries it links after it, in order, and each option that differs
      from upstream's default with its reason. One build, `cargo xtask archives`, compiles every archive from these
      lists with the clang `nya` links, on any host, with no `cmake`, `configure` or `make`: what those would generate
      is generated once and checked in beside the lists. Every archive is compiled with the frame pointer flags of
      R-013, so a stack trace walks through it, R-242. Options favour the general user: a feature is off only where it
      needs a library that is not shipped, its licence is copyleft, or it would break the target's baseline CPU or
      import what R-011 does not allow, and SDL's GPU API is built with its Vulkan backend alone, R-406. `nya` writes
      the licence texts of what an executable links to `out/bin/<name>.licenses.txt`, since most of these licences ask
      for their notice beside a binary. The archives are built from `vendor/` and not checked in. A toolchain is
      distributed as one bundle per host: `bin/` with `nya`, `lib/` whole, `language`, `std`, `engine` and `bindings`
      with the assets they embed, the headers and stubs of R-011 and R-013, and `archives/`, which holds the prebuilt
      archives of every target of the table below, whatever the host, so a build for another target fetches nothing. The
      bundle is compressed as a whole and unpacked where it is installed, and a program carries none of it but what
      R-403 links. `cargo xtask ci full` builds the archives twice, in two directories, and compares the bytes with each
      other and with the hashes recorded in `xtask/archives.toml`. The compile maps its directory away and no source
      reads the clock, so a hash moves only with a pin, an option or the LLVM release. Linux has two archives per
      architecture, one against glibc's headers at the default floor of R-011 and one against musl's, since a C file
      compiled against one libc does not link against the other: glibc's headers turn `strtol` into `__isoc23_strtol`.
      SDL, its three companions and raylib have only the first. A `build.glibc_floor` below the default is an error
      where the program links a shipped archive that names a symbol the floor lacks, naming the library, the symbol and
      the version that has it; a higher floor links as it is. Copyleft is refused, so SDL_mixer ships without mpg123,
      libgme and FluidSynth, all LGPL-2.1, and without its MIDI, whose TiMidity is LGPL or Artistic; dr_mp3, dr_flac and
      stb_vorbis decode in their place. Several sets under `vendor/` may make one archive, `archive` in their `SOURCE`
      naming it, and an archive is refused at its build where two of its objects define one symbol, which the linker
      would choose between by their order, or where it shares one with an archive it links, the two always standing in
      one program; the `SOURCE` that renames it says so. An archive that is refused, for this or for a hash that is not
      the recorded one, is neither recorded nor left where `nya` links it.
- [ ] **R-405** Steam's library never comes with `nya`. The Steamworks SDK Access Agreement, section 1.1, lets a
      licensee "use and locally reproduce the SDK in source code form, solely to develop the Licensee Software", and
      distribute only `redistributable_bin`, "along with the Licensee Software". A program names its developer's own SDK
      in `build.nl`, links it through `build.link_optional`, R-233, and `out/bin/` gets the SDK's library for the target
      beside the executable, an `.apk` holding it inside, R-288, the one file such a program needs that the operating
      system does not ship, R-011. The binding is not shipped either. `nya bind` writes `vendor/steam_api_flat.ni` from
      the developer's SDK in one command, since a binding generated from Valve's headers reproduces their declarations
      and the agreement grants nobody the right to pass those on, section 1.3 reserving every right not granted. How
      `build.nl` states the library's file, and how `nya bind` reads the flat header, which is C++ where R-227 reads C,
      are open, `TODO.md`, Open work: library, engine and shaders.

- [ ] **R-407** An HTTPS request through the shipped `curl` verifies the server on every target with no setting made. On
      `linux` and `android`, where Mbed TLS knows no system store, the shipped archive looks for the system's
      certificates as Go's `crypto/x509` does: the file `SSL_CERT_FILE` names, or, where that is unset, the first
      readable one of `/etc/ssl/certs/ca-certificates.crt`, `/etc/pki/tls/certs/ca-bundle.crt`,
      `/etc/ssl/ca-bundle.pem`, `/etc/pki/tls/cacert.pem`, `/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem` and
      `/etc/ssl/cert.pem`; and beside it every certificate in each directory of `SSL_CERT_DIR`, separated by `:`, or,
      where that is unset, of `/etc/ssl/certs` and `/etc/pki/tls/certs`, on `android` of
      `/apex/com.android.conscrypt/cacerts` and `/system/etc/security/cacerts`. A file or directory that cannot be read
      is passed over. `CURLOPT_CAINFO`, `CURLOPT_CAINFO_BLOB` or `CURLOPT_CAPATH`, once set, is the whole answer: the
      system's certificates are then not read, so a program that pins its own authority trusts no other. When all of it
      together holds no certificate, the transfer fails with `CURLE_SSL_CACERT_BADFILE`, its message naming the two
      variables and every path tried, and no request is sent: a connection goes unverified only where the program itself
      sets `CURLOPT_SSL_VERIFYPEER` to 0. The search is a C file in the curl archive, `vendor/curl/nya_certificates.c`,
      called by a patch to curl's Mbed TLS backend where it loads certificates and finds none set, so the binding stays
      raw, R-403, and C code linked beside it gets the same. The proxy's connection takes the same path. The test, P8: a
      server with a certificate of a test authority answers through `SSL_CERT_FILE` and through `SSL_CERT_DIR`, is
      refused under another authority set by each of the three options, and a machine without certificates gives the
      error naming the paths.

| library                              | linux, glibc                   | linux, musl         | windows                 | android                | none | web |
| :----------------------------------- | :----------------------------- | :------------------ | :---------------------- | :--------------------- | :--- | :-- |
| `box2d`, `box3d`, `ufbx`, `lua`      | all                            | all                 | all                     | all                    | no   | no  |
| `curl`, `sqlite` with its extensions | all                            | all                 | all                     | all                    | no   | no  |
| `monocypher`, `tomcrypt`, `lz4`      | all                            | all                 | all                     | all                    | the first and `lz4`'s block functions | as `none` |
| `luajit`                             | `x86_64`, `aarch64`            | `x86_64`, `aarch64` | all                     | `x86_64`, `aarch64`    | no   | no  |
| `sdl` and its three companions       | all                            | no, R-011           | all                     | no, R-300              | no   | no  |
| `raylib`                             | all                            | no, R-011           | all                     | all                    | no   | no  |
| Steam, the developer's SDK           | `x86_64`, `aarch64`            | no                  | `x86_64`                | `aarch64`              | no   | no  |

"All" is every architecture R-012 lists for that os. LuaJIT has no release for `riscv64` and none for WebAssembly. SDL's
Android backend registers its native functions on `org.libsdl.app.SDLActivity` and four more Java classes, and R-300's
program has no Java. raylib's stands on `native_app_glue`, which R-300's form carries. SDL and raylib reach the browser
only through Emscripten, which `wasm64-web` is not, R-285. No library but the three of the third row builds without a C
library, and `tomcrypt` calls `malloc` and `clock`, so on `none` and web only `monocypher` and `lz4`'s block functions
exist. LibTomMath's archive exists where `tomcrypt`'s does and links after it.

What each library is built as, the decision's measurements in PROJECT_SPEC, Decisions, 2026-12-23, the shipped C
libraries:

- `curl` uses Schannel on `windows` and a vendored Mbed TLS elsewhere. Neither gives HTTP/3, and HTTP/2 needs nghttp2.
  Schannel verifies against Windows' store; off Windows the archive finds the system's certificates itself, R-407.
- `sqlite` is one archive of SQLCipher's amalgamation, sqlean and sqlite-vec, over LibTomCrypt. A database opened
  without a key is plain SQLite, and FTS5, R-Tree, sessions and the math functions are on. A program registers the
  extensions it wants with `sqlite3_auto_extension`, and the link drops the rest. Its defaults are the strict ones: a
  quoted name that names nothing is an error, a schema that came with a file runs only harmless functions, SQL writes no
  shadow table and loads no library, and scratch data stays in memory. A connection may be used from any thread.
- `lua` is PUC Lua 5.5 and `luajit` LuaJIT 2.1, Lua 5.1's language with an `ffi`. They are two languages to a script,
  so neither stands in for the other: a program picks one, and one
  for every architecture of `linux`, `windows` and `android` picks `lua`; neither exists on `none` or web.
- `sdl` is a static archive with every subsystem on. It loads Wayland, X11, PipeWire, PulseAudio, ALSA and Vulkan at run
  time, so the executable names none of them.

Not every target can run every mechanism of the run time. One table says which, and every requirement that depends on a
mechanism names its column.

| os      | guard pages | signals            | address sanitizer   | memory tagging | in-process locals   | simulation | record and replay | threads     |
| :------ | :---------- | :----------------- | :------------------ | :------------- | :------------------ | :--------- | :---------------- | :---------- |
| linux   | yes         | yes                | ASan                | MTE hardware   | yes                 | yes        | yes               | yes         |
| windows | yes         | vectored handler   | ASan                | no             | yes                 | yes        | yes               | yes         |
| android | yes         | chained to ART     | HWASan on `aarch64` | MTE hardware   | yes                 | no         | no                | yes         |
| none    | no          | exception vectors  | no                  | no             | yes                 | no         | no                | no          |
| web     | no          | no                 | in a host engine    | no             | `debug` shadow only | no         | no                | web workers |

- [ ] **R-308** A library, `std/capability`, not the language: it declares the run time capabilities of each target as a
      constant table, a scope of its own outside `std/platform`, without effects, so any module reads it without a
      grant, R-130, and the table above is generated from it and checked against it in CI. Simulation, fuzzing and
      record and replay run on host targets, `linux` and `windows`; code for `android`, `none` and `wasm64-web` is
      tested by running the same `std` tests through the runners of R-287, a headless browser for `wasm64-web` and
      `qemu-system` for `none`. A test that needs a capability its target lacks is skipped only where the table says so,
      and the skip is printed with the column. That it needs nothing more is the acceptance test of R-259.

## Diagnostics

### Every error once, where the reader wrote it

Diagnostics are as good as Rust's and point at the code the reader wrote, never at an instantiation. One cause gives one
diagnostic, and every independent error comes out of one run. Where the fix is certain the diagnostic carries it as an
edit, which the editor offers and `nya fix` applies.

```text
error[N0008]: no function named `entity_hael`
  --> src/game.nl:12:5
   |
12 |     entity_hael(&mut hero);
   |     ^^^^^^^^^^^ not found
   |
help: a function with a similar name exists
   |
12 |     entity_heal(&mut hero);
   |     ~~~~~~~~~~~
```
- [ ] **R-140** Diagnostics are as good as Rust's, by R-309's measure. Each has a severity, a stable code such as
      `N0008`, a message, a primary span with a label, secondary spans with labels in any file, notes, and help. It
      names a file as the command line wrote it, or from the project's root, as a trap does, R-121. It renders with the
      source lines, underlines and `--> file:line:column`, in colour on a terminal and plain otherwise, by the
      compiler's own renderer, 10k diagnostics in under 10 ms, Observability and accessibility in `COMPILER_SPEC.md`,
      and as a `diagnostic` event under `-format json`, R-336. Every span there carries its byte range, its lines and
      columns with their ends, and the source text it covers. A name, field, variant, overload or import that does not
      resolve lists every candidate in scope of the right kind, closest first, capped at 32 with the count beyond, its
      types printed in source syntax with their scope path, ready to paste. No text of a diagnostic names a requirement
      id. `source` says who wrote the message: `compiler`, `std`, `project` or the package path of the compile time code
      that emitted it, R-175, R-246; a diagnostic from a vendored package renders with that path in front,
      `[github.com/someone/engine] ...`, and its message is capped at 1 KiB, so a reader, person or agent, sees whose
      text it is. `nya explain N0008` prints the long explanation as Markdown with an example, and `nya explain +list`
      every code with its one-line summary. Lines and columns count from 1, columns in bytes. An overload candidate is
      listed as `<scope path>.<name>: fn(<parameter>: <type>, ...) -> <result>`, `main.origin: fn() -> main.Transform`,
      a core scalar bare, in the message, a note or a label.
- [ ] **R-141** Help carries edits of two applicabilities: `certain`, which `nya fix` applies and the editor offers
      first, and `suggested`, shown and never applied by `nya fix`. Edits are `certain` where the fix is certain: a
      misspelt name gets the closest name in scope or the import that provides it, a missing `;`, `mut`, case or field
      gets the text to insert. The primary span of a missing `;` is the empty span at the byte after the last token of
      its statement or declaration, where its fix inserts it, the scope line's `N0001` excepted, R-145. That fix is
      certain where the next token is on a later line, is `}` or is the file's end, and suggested where a token that can
      start a statement or a member follows on the same line, `const x := 1 const y := 2;`, since an operator or a comma
      may be missing there instead; before any other token there is no such edit, and a `,` that stands for the `;`, `x:
      f32,` in a struct, is replaced by it; a `limit` it goes on with is R-122's error. A type mismatch offers its fix
      as code: a missing shape attachment as its signature, an unimported `@implicit` with its import, R-279, the
      copying call for a container that does not convert, and `T.{ ... }` for an untyped literal, R-102. The language
      server offers them as code actions and `nya fix` applies them.
- [ ] **R-142** One cause gives one diagnostic. Parsing and checking recover and report every independent error in one
      run, and a value whose type failed is silent downstream instead of cascading.
- [ ] **R-143** Errors point at the code the reader wrote. An error's primary span starts at the first byte of the token
      its message is about: the unresolved or misused name, for a member the name after its `.`, the operator's token, a
      call's callee, the declared name of an error about a declaration, the later of two bindings of one name with the
      earlier a secondary span, an import's `scope` word, and the first token of the statement for an error at a
      statement's site. A failed bound names the clause at the call, not the instantiated body. An import error's
      primary span is the code the importing file wrote. A path that does not load, R-021, or names a file the loader
      refuses, R-306, spans the import's path literal. A scope parameter's failed `requires`, R-240, spans the import
      that sets it, from its `scope` word, and the clause is named in a secondary span. A bad scope argument spans the
      field or the literal, as in a struct literal, R-117. A file that must not stand, a `.ni` beside an `.nl`, R-086,
      spans its file from line 1. A file and a subdirectory under one name span the file's stated name, R-021. A name
      bound twice, a second `@single` instance among them, R-229, spans the later binding, and the earlier one is a
      secondary span. An error inside an expansion names the form as written, R-272. A compile time error carries the
      compile time call stack: it stands at the operation that failed in the innermost frame in code the reader wrote,
      the trapping operation or the `build.report` call, each outer frame a secondary span labelled as a call, innermost
      first, down to the constant or use that started it. An exhaustiveness or initialization error shows the path that
      breaks it: a `switch` that misses a case stands at its `switch` word, the missing values in its message, and a
      read of a place not yet assigned at the read, the branch that skips the assignment a secondary span. By that rule
      a mark's or tag's name includes its `@` or `#`, an error about a mark stands at its `@` and one about a mark's
      argument at the argument; a misplaced or mistyped argument, a type mismatch, the value a conversion refuses and
      the expression an unimported `@implicit` would convert stand at that expression, the arm's value where the type of
      an arm is wrong in a `switch` used as one; an error about a type stands at the type as written, `Header` in
      `meta.size_of(Header)`; an index at its `[`, an address-of at its `&`; a refused assignment and a missing `mut` at
      the place written, its binding a secondary span; a missing field and an untyped `.{ }` at the literal's `.{` or
      `T.{`; an unreachable arm at its `case`, R-046; an operator that chains with another of an unrelated group at the
      second operator, R-269; two imports that conflict at the second import's `scope` word; the first byte that does
      not lex; a missing return at the body's closing `}`; a bare value at the value; a default that is not trailing or
      not allowed at its parameter's name; a refused `tail`, `?` or `!` at that word or operator; a refused capture at
      the captured name; an operand an expression form rejects, `else 2`, at that operand, R-272; a failed `requires` of
      an instance at the instance's type name, and an error found while checking one instance's body at the failing
      code, naming the instance, R-084; a field path error at the constant's declared name; a second crash handler at
      its declared name, the first a secondary span; a call of a function value that leaves out a defaulted argument at
      its callee, R-016. A failing `meta.zero(T)`, `meta.default(T)` or instantiation stands at its callee's first byte,
      `meta`, and a type error on one of its arguments or an index at that operand. A diagnostic's location, its `-->
      file:line:column` and the start of its JSON span, is the first byte of its primary span.
- [ ] **R-144** Warnings never stop a build, in any mode, and fail `nya check` where the build program says so,
      `build.check(builder, .{ warnings = .failed })`, as the default one does for `nya check release`, which CI runs.
      Each warning is silenced only by the explicit form it asks for, such as `limit none`, never by a pragma.
- [ ] **R-145** Every diagnostic code has a golden test under `tests/diagnostics/` holding the source and the rendered
      output, `-format human` without colour, and a change to a rendering is a reviewed diff. A golden is rendered by
      `nya check`. Beside one whose code only another command gives stands `<code>.command`, which names that command
      and how each process it starts ends, and beside one whose code needs a failing read `<code>.read_fails`, which
      names the reads that fail. Each runner renders a golden on a simulated platform that holds `std/` and lets those
      reads fail. A code is `N` and four digits, allocated in order of first use from `N0001`, the missing scope line,
      whose primary span is the file's first token that is not a comment, the code standing where the scope line
      belongs, or the file's end when there is none, R-143, and never reused; the table in
      `crates/frontend/src/diagnostic.rs` holds every code, and `nya explain +list` is generated from it.
- [ ] **R-309** "As good as Rust's", R-140, is measured: a generator takes valid programs and applies one seeded
      mutation, a rename, a deleted token, two swapped arguments or a changed type, and a case passes when exactly one
      diagnostic comes out, its primary span overlaps the mutated bytes, and where the mutation has a certain fix,
      R-141, applying the fix restores a program that checks. A deleted `;` whose statement goes on on the same line has
      no certain fix, R-141, and passes when the one diagnostic overlaps and carries the `;` as a `suggested` edit. The
      pass rate is a tracked budget in `benches/budgets.toml`, 90% at first and raised by dated decisions; beside it the
      suite tracks, per rename mutation, the rate at which the diagnostic's candidates of R-140 hold the original name.
      Golden tests, R-145, stay for rendering.
- [ ] **R-146** After `value.` the language server completes the fields of the value's type, a distinct type's being its
      base's, R-033, then every function attached to it, R-185, whose receiver takes that value, one value or a batch,
      R-186, inherited ones included, R-033.
- [ ] **R-437** The language server shows inlay hints: after the name of a `let` without a written type, `let x := ...`,
      of a name a pattern binds and of a loop's variable, its type, `: u64`. There is none where the text names the type
      already: a value written `T.{ ... }`, `T.(value)` or as a string or boolean literal. A second kind stands before a
      call's argument, the parameter's name, `amount:`, but where the argument is a name or a member of that name, or
      the parameter has none. A third kind marks each `!` and `?` that may return early, R-036, `returns` behind the
      operator. Each kind is on by default and switched off by itself, `types`, `arguments` and `returns` under
      `nya.hints` in the client's settings. A type is written as that file would write it; a hint leads to the
      declaration of the type, and one after a `let` is usable as an edit that writes the type, `let x: u64 = ...`, with
      the import that needs, R-438, and carries no edit where the file cannot name the type. Only the range the client
      shows is answered. A type or a call the checker cannot tell yet has no hint, never a guess.
- [ ] **R-438** The language server imports by itself. Completion offers the public names of scopes the file does not
      import, each naming its scope beside its label, and accepting one writes `scope.name` and adds the scope's import;
      the prelude's names, which every file sees, R-258, are offered as they are and never with an import. The same is a
      code action on a name nothing declares, one action per scope that has it. The scopes are the project's files and
      the toolchain's: `std`'s, the engine's, `scope "engine/window"`, and the bindings of the shipped C libraries,
      `sdl.SDL_Init` with `const sdl := scope "sdl";`, R-021, R-403, each once where the project holds the toolchain's
      directories, for a file outside any project the toolchain's alone, R-442, and none that the project's root has a
      scope of its own for, whose import would be R-021's error. A scope the file does not import is offered by its
      own name too, `sdl`, and accepting it adds the import alone. A name that is not `pub` is never offered, nor a
      scope the file imports already, whose names are written through that import. One answer holds a part of what
      there is and then says that it is incomplete, so that the next letter asks again. The whole name stands first,
      then the project's names, then those of the scopes the file imports, `std`'s, the engine's and the bindings', so
      that the toolchain's thousands never take the place of the project's; the scopes themselves have a small part of
      the places. The import, `const list := scope "std/list";`, takes its place by path among the imports at the top
      of the file, or stands under the scope line; its name is the one the scope states, R-238, with its directory's
      before it where the file has that name or cannot declare it, a directory left out whose name makes no
      identifier. While the index of these names is still being filled, a completion says that it is incomplete, and a
      client asks again as the name grows.
- [ ] **R-439** What the server says of a place. Hover shows a declaration as it is written, without a function's body,
      its `///` text, a constant's value, a type's size and alignment, and where it is declared; of any other expression
      its type. A place belongs to the name it stands in, and to the one that ends there where no other starts, for
      hover, definition, references and rename alike. Completion offers, where a value goes, the names in scope, the
      keywords and the prelude's forms; after `scope.` that scope's public names; in an import's path the directories
      and files there; after a `.` before which no value stands the variants of the type the place wants; in a literal
      the fields not yet written. What gives a value of the type the place wants, a function by its result, comes first,
      but that after `value.` the fields stand before the functions, R-146, and it orders each of the two. Signature
      help shows each overload of the call around the cursor, the parameter being written marked. Completion and
      signature help answer in a file whose text at the cursor does not parse. What needs a part of the checker that is
      not there yet is left out, never guessed.
- [ ] **R-272** An expansion keeps the identity of the form it came from. An error inside one names the form as written,
      `if let`, `for` or the user's operator, at the use, with a note showing the expansion for a user operator or macro
      and none for the prelude's. An arm, a binding or a temporary a template generates never warns, and a `std/check`
      check finds a form by that identity, as the bare `while` warning does, R-067. `nya format`, the language server's
      go to definition, rename and completion read the tree as written, never an expansion; a hover on a use and
      `nya query expand -at <file:line:column>`, R-340, show its expansion, with the spans of R-273. Nor does a check
      over branches report the branch a template's quote writes over an eager operand, its condition: branching on that
      operand is what a control form is, so `std`'s `if` and a program's own control form take one shape and no
      allowlist names either.

## Speed and hot reload

### Compile speed

The frontend is held to a million lines per second per core, and a whole cold debug build to a million lines per second
on 8 cores, as the minimum; the warm build has a budget that only a dated decision raises. The three ceilings against C
and `clang` are requirements too, gates from the refactor of R-378 on, and every other row is a target, measured at the
phase it names or else at P4. Files, bodies and functions are independent work, so they run in parallel, and only a few
steps wait on the whole program. Debug builds generate code through LLVM, per file ahead of time and, under `nya run`,
per file at the first call into it, and cache it; ahead of time on Linux, TPDE compiles the same LLVM IR once its trial
passes, R-294; release builds go through LLVM in parallel units.

| what                                              | budget              | measured by                    |
| :------------------------------------------------ | :------------------ | :----------------------------- |
| frontend: parse, fold, names, signatures, per core | over 1M lines/s   | `benches/compile_frontend`       |
| body check, templates expanded, 1M lines, 1 core | under 0.7 s, from P2 | `benches/compile_body`         |
| full check with compile time code, 1M lines       | target set at P4    | `benches/compile_check`          |
| cold debug build, 1M lines, 8 cores               | under 1 s, the minimum | `benches/compile_cold`          |
| warm build, machine code and constants cached     | under 1 s           | `benches/compile_warm`           |
| body edit keeping its summary, rebuilt            | under 8 ms          | `benches/compile_incremental`    |
| completion and hover after an edit, p99           | under 50 ms         | `benches/language_server_edit`   |
| body edit, open file's diagnostics published, p99 | under 50 ms     | `benches/language_server_edit`   |
| summary edit, diagnostics published; warm `nya check` after a body edit | under 200 ms | `benches/language_server_edit` |
| `nya watch`, edit saved to patch pending in agent | under 10 ms from the first inotify event | `benches/hot_reload` |
| hot session start, `nya run` to `main`'s first call, 1M lines | under 100 ms, lazy per file, a target | `benches/hot_reload` |
| `nya watch`, pending patch to the swap            | the next safe point, reported | `benches/hot_reload`   |
| constant edit, per regenerated function           | target set at P4    | `benches/hot_reload`             |
| compile time code against the debug executable    | about 1/100, measured at P3 | `benches/compile_time_execution` |
| nyangine compile time corpus, per item            | a budget per item, set at P3 | `benches/compile_time_execution` |
| build against `clang` on the C twin, same mode    | ceiling 1.5 times   | `benches/compile_twins`, wall time |
| release executable against `clang -O2` C          | ceiling 1.5 times, each program | `benches/runtime_release`, wall time |
| debug executable against a C debug build          | ceiling 2 times, each program | `benches/runtime_release`, wall time |

- [ ] **R-014** The frontend, parsing, the syntax-only fold of operator chains, R-269, name resolution and signatures,
      runs above one million lines per second per core over the whole program, a fixed budget. Checking bodies,
      templates expanded, is held under 0.7 s at 1M lines on one core from P2, its gate, and with their compile time
      code has a target of its own, set at P4, the table above. Under `nya run` and `nya watch` on the host, and under
      `nya watch` on every other target that patches, R-287, code generation is lazy: a debug or dev build generates the
      uncompiled functions of a file that the program reaches at the first call into it through the table of R-019,
      through LLVM's ORC JIT, R-069, so a cold start compiles only the files it runs, and the compiler stays beside the
      program. Every other build, `nya build`, `nya run` in `release` and a cross-target one in every mode, generates
      ahead of time the functions the program reaches and no other, R-197, and writes the executable. A cold debug build
      of one million lines on 8 cores finishes under 1 s, the hard gate from P4, from LLVM at `-O0` with fast
      instruction selection, or on Linux from TPDE once its trial passes, R-294, one module per file of at most 100
      function instances, parallel jobs and the cache of R-017. A warm build, every function's machine code and every
      compile time result cached, R-017, finishes under 1 s. The gate and the warm budget are raised only by a dated
      decision. One million lines per second for a whole debug build is the minimum, not the goal, which is as fast as
      possible. Three ceilings hold beside it, and a ceiling is no target, since nya aims to be well under each: a
      `release` program takes at most 1.5 times the run time of the same program in C under `clang -O2`, the price of
      its safety checks; a `debug` program at most twice that of a C debug build; and a build at most 1.5 times what
      `clang` takes for the C twin in the same mode. They are gates from the refactor of R-378 on, on wall time on the
      reference machine, but for the `debug` programs that broke theirs on 2026-12-31, each of which is reported with
      its measured value, which may only fall. The gate of the `debug` ceiling is not built yet, `docs/TODO.md`. The
      stage and memory budgets under Compiler architecture, in `COMPILER_SPEC.md`, are targets from P0 and gates from
      P4.
- R-015, parallel parsing, checking and code generation, is in `COMPILER_SPEC.md`.
- R-017, the machine code and compile time cache under `out/cache/`, is in `COMPILER_SPEC.md`.
- R-069, LLVM IR as the one lowering for the CPU and LLVM's pinning, is in `COMPILER_SPEC.md`.
- R-294, the lowering fast instruction selection handles, and TPDE for `debug` on Linux, is in `COMPILER_SPEC.md`.

### Hot reload

`nya watch` runs a debug or dev program beside the compiler and patches every saved change into it, code and data files
alike, without losing the context. Every call goes through a table, and a patch swaps table entries at a point the
program's own loop names. A change no patch can carry reruns `main` in the same process, the context kept.

```nya
// `nya watch square.nl` runs the program beside the compiler. On save it rebuilds whatever changed, data files and
// compile time code included, has the patch pending under 10 ms from save and swaps it in between two frames. The
// context survives, and with it the app state in `context.state`, so the square stays put while its code and colours
// change. A change no patch can carry, such as a layout, reruns `main` in the same process with the context kept: a
// state field whose layout and pointees are unchanged carries over, and a new field takes its default. A save that
// fails to compile or to pass a configuration file's clauses keeps the old program running and shows the error.
const SQUARE_CONFIG := serde.nc_parse(SquareConfig, file.embed("square.nc"), meta.arena())!;

const square_update := fn(view: *mut window.Window, delta_time_s: f32) {
    let square := &mut context.state.square;
    let direction := f32x2.{ input.axis(.left, .right), input.axis(.up, .down) };
    square.position += direction * SQUARE_CONFIG.speed_pps * delta_time_s;
};
```

- [ ] **R-312** The language server answers completion, hover, signature help and the inlay hints of the range shown at
      a p99 under 50 ms, a completion that reads the index of public names, R-438, among them, references and a rename
      at a p99 under 500 ms, and publishes diagnostics for the open file at a p99 under 50 ms after a body edit and
      under 200 ms after an edit that changes a summary, on the 1M-line corpus, measured in the simulated session suite.
      `nya check` attached to a warm database, R-351, reports a one-file body edit's diagnostics under 200 ms from the
      command's start; cold, it reports its time against the frontend budget of R-014.
- [ ] **R-016** An edit to one function body that keeps its summary, its signature, the values of the constants it
      defines and the layouts it uses, is rebuilt in under 8 ms, ending when the changed function's object, compiled
      alone as its revision's ORC module, is handed to the agent, and is pending in the hot reload agent under 10 ms
      from the save's first inotify event, whatever the program's size; the swap happens at the next safe point, R-019,
      so it shows from the next frame, and `benches/hot_reload` reports both times, its watcher included. Only that
      function is checked and generated again, and it is patched through the call table, R-019, without relinking:
      code per function exists only on the ORC path, and ahead of time objects stay one per file module, R-069. The
      executable on disk is rewritten afterwards, off the path to the running program, a target under 60 ms at 1M
      lines. A default argument is part of the signature, R-063, so editing one rechecks the
      callers. Under `nya watch`, `dev` inlines only `std` functions and functions marked `@inline`, R-073, so a project
      function has no inliners and its edit regenerates one function; `nya build dev` inlines as `-O1` does, and
      there an edit to an inlined callee also regenerates every function that inlined it, found through the cache keys
      of R-017. A constant edit regenerates the functions whose IR folded it, found by the same keys, with a budget per
      regenerated function of its own, not this one.
- [ ] **R-018** `nya watch` runs a debug or dev build through LLVM's ORC JIT, R-069, and patches it on every save, on
      every target whose system allows writable-then-executable memory, R-287; on `none` and `wasm64-web` it rebuilds
      and restarts the program instead, carrying `context.state` over by R-029's rule; on `wasm64-web` that restart may
      reinstantiate the module in the open page. `nya run` and every other command never patch. It watches every source
      file and every file `file.embed` read, rebuilds whatever changed, compile time code and the data files it reads
      included, compares every function and constant by the hashes of R-017, patches what changed and prints each
      patched name with its file and line. A changed signature patches the function and every caller in one revision,
      and while a thread still runs a caller's old code the revision is not applied and `main` reruns, R-029, the event
      naming that caller. A save that fails to compile, or an `.nc` or `.ns` file read through `file.embed` that fails
      its clauses, patches nothing: the old program keeps running and the diagnostics print. The context survives every
      patch, and with it `context.state`; a change no patch carries reruns `main`, R-029. Each patch is a numbered
      revision, and `nya watch` writes its events, R-336, `pending`, `applied`, `rejected`, `rerun` and `held`, each
      with its revision, R-352. While a revision is rejected every line it prints carries `running 14, source 15`, and
      `nya query` and `nya test affected` against the watched program say so. A deleted function's slot points at a
      stub that traps with kind `hole`, naming the symbol and the revision that removed it; constant data of an old
      revision stays mapped for the session; pending patches coalesce, only the newest applied at the safe point; a
      changed `#program.Startup` function prints that it was not rerun and a restart applies it, R-206; and an invariant
      or a check at a safe point, R-135, that fails under `nya watch` names the revision it first failed in, `[revision
      14]` in its frame, R-242, from P7.
- [ ] **R-019** In a debug or dev build run through ORC, under `nya run` and `nya watch`, R-014, every call, every
      registered callback and every function value stored in data, a comparator or a struct field, goes through a slot
      of a table indexed by stable symbol, R-025, never a raw address; only `nya watch` patches, R-018. Patching a
      function updates every caller and every stored value at once, at a
      safe point, the call `hot.safe_point()` that the program's loop makes between frames, every worker of a
      `thread.group` or a pool between jobs and a thread of `thread.start` in its own loop, never in the middle of one:
      a patch applies once every running thread has reached one, the main thread, those of `thread.start` and
      `thread.group` and the workers of a pool alike; a thread that never reaches one holds the patch pending, and `nya
      watch` names it after one second. Code a frame still runs stays mapped until that frame returns. Every ahead of
      time build calls directly. A function value in a constant is stored as its stable symbol and lowered to the slot
      index here and to an address in an ahead of time build, R-290, and a `c_fn` is a fixed trampoline through its
      slot, R-201.
- [ ] **R-029** Under `nya watch`, a change no patch can carry, a changed layout of a type live data uses, a changed
      signature while a thread still runs a caller's old code, R-018, or a changed `main`, reruns `main` in the same
      process at the next safe point, R-019, with the context kept: its allocator, arenas, platform handles, window and
      device, and `context.state`. The engine's `app` and `window` reuse the window and device the context already
      holds. A type of `context.state` whose layout changed carries over field by field through reflection, R-160: a
      field of the same name keeps its value only when the layout fingerprint of its type and of every type it reaches
      through a pointer, a slice or a `std` container is unchanged, so no old-layout value is read with the new layout;
      otherwise the type's attached `migrate` hook rebuilds it from the old value, and without one the rerun is refused,
      the old program kept running and the field named. A new field takes its default, and a removed one is dropped,
      each printed. Locals and threads start over. On `none` and `wasm64-web`, where nothing is patched, every save
      restarts the program and carries `context.state` over by the same rule, R-287.

## One program for every build

### No conditional compilation, no declaration order

Every build checks the whole program for its own target, so code for another platform or mode cannot rot. The whole
program is every file of its own, and of `std` the declarations it reaches, its functions, types and constants: a
mistake in a declaration of `std` it does not use, a syntax error too, shows in `nya check` over that file, not in its
build. A platform choice is an ordinary `if` or `switch` on a compile time constant, and the unreached side costs
nothing in the executable. Names resolve on demand, so a file reads in any order.

```nya
const main := fn() {
    if build.target.os == .windows {
        console_attach();
    }
    run();
};

// Declared below its use: declarations have no order.
const console_attach := fn() { ... };
```

- [ ] **R-197** There is no conditional compilation. Every declaration and every branch is checked in every build mode
      for the build's own target, and there are no feature flags. `build.target` and `build.mode` are ordinary compile
      time constants, and `if build.target.os == .windows` is an ordinary `if`, checked on both sides. On the side of an
      `if` or `switch` whose condition is a compile time constant that is false, names, types and signatures are checked
      and nothing runs, except the arm R-075 drops unchecked, an `if let` over a compile time `.none` in an `unroll for`
      copy: no constant evaluated only for that side, no `requires` over values, no instance created or its body
      checked, no macro expanded, so `size_of(c_long)` there is checked as a type and never evaluated, and a
      Windows-only `requires` passes on Linux. Code generation drops the side that cannot run, and every function the
      program does not reach, in every mode and for every target, so a subsystem a program does not use costs nothing in
      its executable and links no library. Both are checked all the same, so an error in a function nothing calls fails
      `nya build` as it fails `nya check`, and no function is found broken only once it is first used. The program
      reaches what the exact call graph, R-053, reaches from its roots: from a reached body, every function it calls,
      those its operators, its forms, its `defer` blocks and its releases call among them, and every function it holds
      as a value, itself or in a constant it names. The roots are the root function of the build mode, R-248, which
      calls `main` or runs the tests, and what is entered from outside: each `@c_export` function, R-201, and the
      `@crash_handler`, R-121. A callback handed to C is a value where it is handed over. `build.nl` is a program of its
      own with roots of its own. An `asm` block for another architecture than the target's is checked by that
      architecture's LLVM assembler, every one of which `nya` links, R-241. Inside `build.nl`, `build.mode` and
      `build.target` are those of the metaprogram's own run, and `builder.mode` and `builder.target` those of the
      program being built; compile time caches key on the target, so a constant that both `build.nl` and the program use
      is evaluated once for each and may differ.
- [ ] **R-198** Declarations have no order. A name is resolved when something needs it, wherever and however it is
      declared, so a constant, a type or compile time code may use what is declared below it, in another module, or
      constructed by another compile time function, R-170. Imports may form cycles, R-024: two files may import and call
      each other freely. A cycle of compile time dependencies, a value, type or expansion that needs itself to be
      computed, is the one real cycle and an error that names each step, found while typing, reported once per cycle
      and starting at the step with the smallest stable key, so its text never depends on which thread found it. Its
      primary span is the use through which that step needs the next, the field's type or the reference to the
      constant, for a member the name after its `.`, R-143, and each other step's use is a secondary span.
      `const T := struct { next: ?*T; }` is no cycle, since a pointer's layout needs no pointee layout; a field of type
      `T` by value is. The one place position counts is the header block of forward declarations, R-256, which says what
      a scope provides and changes no resolution.

## Porting support

### Porting nyangine

nyangine, a C engine, is the language's proving ground and the source of its `std` and of the engine that ships beside
it. The port writes each engine module anew in nya in this repository, by a table of one canonical form per C form, and
a C form without a row is a missing language feature. The table grows as the port meets forms it does not hold yet, and
a row added is a language decision. The C nyangine stays in its own repository, built by its own `./build`: a reference
to read and an oracle to run, whose tests and headless gnyame give the per-seed outputs the port must equal. No C of the
engine is imported, linked or built here. The port does not wait for the compiler to finish: from P3 on, every phase
gate ports one real nyangine file by this table and matches its C twin: P3 a small file of its mathematics, P5 a pure
leaf and an arena and a pool, P6 tagged unions, P9 the job system, the phases between them a file of what they add. So a
form the table lacks shows up in the phase that needs it, not at P11.

| nyangine C                                       | nya                                                             |
| :----------------------------------------------- | :-------------------------------------------------------------- |
| `nya_pp(...)` metaprogram deriving declarations  | a compile time function returning types or values, R-170        |
| container and generic macros                     | a parameterised `struct`, R-051                                 |
| `NYA_TRY(call)`, out-parameters zeroed on error  | `Result(T, E)` and `!`, R-035, R-036                            |
| `a / b` and `a % b` on signed C integers         | `math.div_truncate(a, b)` and `math.rem_truncate(a, b)`, R-116  |
| `x >> n` on a signed C integer                   | `math.shift_right_arithmetic(x, n)`, R-116                      |
| `&`, `\|`, `^`, `~` on a signed C integer        | over `math.bits(x)`, R-116                                      |
| an error carrying its call chain                 | an error recording each `!` and `meta.caller()`, R-036, R-063   |
| `nya_lambda`                                     | a function literal as a `$` argument, R-053                     |
| a callback looked up by name                     | `std/registry`, R-053, R-263                                    |
| a fixed capacity array and its ceiling           | `T[N]`, an `Array(T, N)`, and a named constant, R-277           |
| an arena parameter                               | `*mut arena.Arena`, R-189                                       |
| a reflected struct                               | `std/meta`, R-072                                               |
| a `.nya` file a person edits, a configuration, a theme, a component | a `.nc` file, R-410                          |
| a `.nya` file a program writes, a save, a map, a prefab, and its binary form | an `.ns` file, R-408, R-409        |
| the `pp.abi` surface                             | `pub` declarations, `@c_export` where C still calls, R-058      |
| a system with `before` and `after` edges         | a `#`-tagged function found by `meta.tagged`, R-175             |
| `#if NYA_WITH_<NAME>` components                 | nothing: always compiled, the unreached dropped, R-197          |
| the crash funnel                                 | `@crash_handler`, R-121                                         |
| a function over the entity struct                | an attached function, one value or batch, R-185, R-186          |
| a prefixed function family, `nya_rng_`           | functions attached to the type, R-185                           |
| `(u8 buffer[], u64 size)`, a buffer and its size | one `Slice(*mut u8)`, R-047                                     |
| overloaded C functions                           | overloads of one name, R-186, R-205                             |
| a designated initializer call                    | a function taking an options struct with defaults, R-117, R-205 |
| a C function with a defaulted trailing argument  | a trailing default, R-063                                       |
| a struct zeroed with `memset` or `= {0}`         | field defaults, R-117, or `meta.zero(T)` where every zero is valid |
| a nullable C pointer                             | `?*T`, R-254, R-057                                             |
| mutable statics and singletons                   | `context`, R-200                                                |
| `NYA_BITFLAGS` and bit constants                 | `flags(E)`, R-204, and `b1` fields, R-239                       |
| `__attribute__((constructor))`                   | `#program.Startup`, R-206                                       |
| a C callback                                     | a `c_fn`, R-201                                                 |
| C11 atomics                                      | `Atomic(T)`, R-202                                              |
| `nya_print` and `nya_format_concat`              | `io.println(f"...")`, an f-string, R-209, R-281                 |
| `./build` and `nyangine-build`                   | the ported engine's `build.nl`, run by `nya build`, R-008, R-196 |
| the code generators of nyangine's build          | compile time code, or a `build.nl` message handler writing data, R-196, R-260 |
| bindings for other languages, Lua among them     | one pass over reflection writing a C ABI binding for any language, R-179 |

```nya
// A callback looked up by name becomes a registry: a name read from a save file or the console picks the function.
const EFFECTS := registry.Entry(fn(entity: *mut Entity))[_].{
    .{ name = "heal", function = heal },
    .{ name = "poison", function = poison },
};

const effect_apply := fn(name: String, entity: *mut Entity) {
    if let .some(effect) := EFFECTS[..].find(name) {
        effect.function(entity);
    }
};
```

- [ ] **R-190** Every form nyangine's C uses has exactly one nya form, listed in the port table above, and the port
      translates by that table alone. A form with no row is a missing language feature, added before the port moves on.
      A ported module passes `nya fix` and `std/check` with nothing to change.
- [ ] **R-191** A module counts as ported in nyangine's module order, std, core, renderer, ui, lib; it may be written
      ahead of its turn, How a module moves. A module is written anew in nya, its tests ported with it, and is ported
      when those tests pass under `nya test` and its outputs per seed, its tests' and gnyame's headless simulation's,
      equal the C nyangine's, run from its own repository. The C nyangine the oracle runs is built with
      `-ffp-contract=off`, as `nya` builds C, R-013, since clang contracts `a * b + c` into a fused multiply-add by
      default and every physics step would differ in the last bit; the oracle refuses to compare against a build that
      lacks the flag. It is built with `nya develop cc`, the clang that `nya` links. A ported module becomes part of
      `std` or of the engine, which ships with `nya` beside `std`, its modules under `lib/engine/`, R-021, by the cut in
      PROJECT_SPEC, The standard library. The oracle pins one C nyangine commit per module, the one it was ported from,
      recorded in `tests/oracle/pins.nc` and built in a worktree, so a later C change never turns a ported module red; a
      re-pin is a dated change that re-runs the module. Outputs compare as typed values and state hashes over bit
      patterns, never as formatted text: a test whose only output is text prints integers and the bits of floats on both
      sides. The oracle compares per file, not per module, so ports run in parallel, each file against its C twin.
      `std`'s generator is ChaCha8Rand and its maps iterate in insertion order, R-226, while the C nyangine has its own
      generator and map order, so an oracle run draws from `random.Nyangine`, a nyangine-compatible generator
      `std/random` keeps for this alone, set with `with context.random`, and compares maps as sets of entries. From P3
      on, every phase gate ports one real nyangine file as a probe and compares it with its C twin for 100 seeds, Plan:
      P3 a small file of its mathematics, P5 a pure leaf and an arena and a pool, P6 tagged unions, P9 the job system,
      the phases between them a file of what they add.
- [ ] **R-196** The port has no preprocessor and no build script beside `build.nl`. The ported engine builds through its
      metaprogram `build.nl`, run by `nya build`, R-008; nyangine's `./build` and `nyangine-build` stay with the C
      nyangine in its own repository. Every job of nyangine's `pp` and of its build's code generators becomes compile
      time code, R-070 to R-084, a compile
      time literal, R-195, a `build.nl` request or message handler, R-078, R-260, or a compiler feature, and
      `nyangine-pp` is not ported. A job none of them can do is a missing language feature, R-190.
- [ ] **R-205** A C function with overloads becomes overloads of one name, R-186, and a designated initializer call one
      function taking an options struct with defaults, R-117.
- [ ] **R-179** The ported engine's bindings for other languages are generated: a compile time pass over reflection,
      R-160, writes C ABI bindings, R-058, R-201, with no hand written binding, and the Lua bindings built on them pass
      the port's Lua tests. A nya program never links the C nyangine.

# Programs and their quality

## Effects and simulation

### Every effect through the context

A program is a function from its inputs to its outputs. Every effect is a call through a table in the context, and only
the platform modules of `std` hold the real tables, so a module's grants are its effects. A test swaps a table for a
simulated one with `with`, and the whole program runs from a seed.

```nya
// The build grants effects per module; the simulation core is granted nothing, so it is pure.
const main := fn(builder: *mut build.Builder) {
    build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    build.grant(builder, "src/main.nl", .{ "std/file", "c/sdl" });
    build.grant(builder, "src/simulation", .{});
};

// A test runs a block on the simulated platform; every file call inside crosses `simulated`.
#test
const save_survives_a_failing_disk := fn() -> Result(void, error.Error) {
    let mut simulated := sim.platform(.{ seed = 7, faults = .{ .{ kind = .write_fails, weight = 1 } } });
    with context.files = &mut simulated.files {
        save_write("slot1")!;
    }
};
```

- [ ] **R-130** A library check, `std/check`, not the language: effects reach the system only through the platform
      modules of `std`, a list the toolchain fixes: `std/file` (`context.files`), `std/net` (`context.network`),
      `std/clock`, `std/entropy`, `std/thread` (`context.threads`), `std/process` (`context.processes`), `std/platform`
      (`context.platform`), which is signals, the keyring, the other programs of the user and what the machine has,
      `std/terminal` (`context.input` and `context.output`), carrying standard input, output and error whether or not
      they are a terminal, so a module that calls `io.print`, `io.println`, `io.eprint`, `io.eprintln` or `io.input()`
      reaches it through `std/io` and is granted it, `std/jit`, R-182, `std/mmio`, R-181, and `std/web`, the DOM and
      page storage on `wasm64-web`, R-285. The engine, which ships beside `std`, adds `engine/window`, `engine/audio`
      and `engine/gpu` (`context.gpu`) to the list in P12, each with every scope under its path, a grant naming them so,
      `"engine/window"`, R-021; `std/gpu`, the shader compiler of R-090 to R-096, has no effect and needs no grant, nor
      does `std/capability`, the constant table of R-308, which crosses no effect table. `std/os/*` is reachable only
      from them. A grant names only these and C libraries, each as `"c/<library>"`, `build.grant(builder, "src/db", .{
      "c/sqlcipher" })`, the effect of a program's own `@c_import`s of that library, R-057, and of its calls into a
      shipped one, R-403, `"c/sdl"` for `scope "sdl"`. The platform modules are the only `std` modules that reach
      `@c_import`, `asm` or an intrinsic with an effect, R-247, but for five, whose full list `std/check` holds by name:
      `std/crypto`, which reaches `monocypher` and `tomcrypt`, `std/cpu`, which asks the C library, the system and, by
      `asm`, the processor what the processor is, and `std/profile`, which reads the processor's time counter by `asm`,
      need no grant and ask none of their callers; `std/db`, which reaches `sqlite`, needs the grant of `std/file`, and
      `std/http`, which reaches `curl`, that of `std/net`, as the modules that import them do. Until P7 `std/io` calls
      the C library itself too, a row of PROJECT_SPEC's temporaries. The shipped bindings are no `std` modules. A grant
      covers the modules under its path, the longest path winning. A pure module, one granted no platform module, that
      calls an effect table of the context, R-224, or reaches a platform module through its imports, R-248, is a compile
      error. So is a module that reaches an `@c_import` of a library its grant does not name as `"c/<library>"`, R-057,
      a pure module among them, and a module that calls the effect table of a platform module its grant does not name,
      `context.clock.now()` in a module granted only `std/file`: each table belongs to the platform module this list
      pairs it with, `context.files` to `std/file`, `context.network` to `std/net`, `context.clock` to `std/clock`,
      `context.entropy` to `std/entropy`, `context.threads` to `std/thread`, `context.processes` to `std/process`,
      `context.platform` to `std/platform`, `context.gpu` to `engine/gpu`, and `context.input` and `context.output` to
      `std/terminal`, and to `engine/window` and `engine/audio` beside it. "The core never touches the disk" is an
      import rule. That it needs nothing more is the acceptance test of R-246, R-247 and R-248. A module granted
      nothing, `build.grant(builder, "src/simulation", .{})`, is pure, and so is a module no grant covers: least
      authority by default, with a warning naming the closest grant. A grant error's primary span is the offending
      expression from its first byte: an import a grant does not allow, `std/os/*` from a module that is not a platform
      module among them, at its `scope` word; a call of an effect table, `context.clock.now()`, at the call; a grant
      naming what no grant may name at its string literal; and a call of an `@c_import` function whose library the
      module's grant lacks at that call, the `build.nl` grant a secondary span, with a certain fix adding the library to
      it, R-057, R-141.

- [ ] ~~**R-131** `build.nl` substitutes one module for another with the same exports.~~ Replaced by R-224: the real and
      the simulated platform are two effect tables in the context, swapped by `with`.
- [ ] **R-132** A library check, `std/check`, not the language: `build.nl` grants the platform modules per package and
      per module, not per executable. A vendored package that was not granted `std/net` cannot import it, whatever else
      the executable may, which the check reads from the import graph, R-248. A single-file program has no `build.nl`
      and is granted, as the project's own modules of a directory without one are, R-440, every platform module and
      every C library it can link, R-013: the platform's and the shipped ones, R-403, so one file opens a window through
      `scope "sdl"`. That it needs nothing more is the acceptance test of R-246 and R-248. A grant path that is a git
      import path, R-286, written without `@`, names that package and the modules under it, as `grant_requests` names
      them.
- [ ] **R-224** Libraries, `std/context` and `std/sim`, not the language: a program is a function from its inputs to its
      outputs, and every effect is a call through the effect tables in the context: `context.files`, `context.network`,
      `context.clock`, `context.entropy`, `context.input`, `context.output` (the terminal, and the engine's window and
      audio), `context.threads`, `context.processes` (child processes, exit), `context.platform` (signals, the keyring,
      the other programs of the user, what the machine has), `context.gpu`, a field that `engine/gpu` adds, R-200, and
      `context.environment`, read only. Beside them stands `context.allocating`, an observer of the allocations, which
      reaches nothing outside the program. Every `std/file` call, writes included, crosses `context.files`:
      `file.read_all(path, memory)` reads a file in one call and returns `Result(Slice(*u8), file.Error)`,
      `file.write(path, bytes)`, `bytes` a `Slice(*u8)` or a `String` as `File.write` takes, returns `Result(void,
      file.Error)` and is atomic by default, writing a temporary file in the same directory and renaming it over `path`,
      the temporary's name unobservable, a path is a UTF-8 `String` `file.Directory.open(path)` returns
      `Result(file.Directory, file.Error)` and its `entries()` yields one `Result(String, file.NotUtf8)` per entry, so a
      directory entry that is not UTF-8 is an error item, `file.NotUtf8`, holding its `bytes`, and every file error is a
      variant of `file.Error`, `union { not_found: file.NotFound; failed: file.Failure; }`, each payload a struct of the
      `path`, the `operation` and the system's code, `file.NotFound` attaching `exit_code` 66 and `file.Failure` 74,
      R-242. `file.File.open(path)` and `file.File.create(path)` return `Result(file.File, file.Error)`;
      `File.read_all(memory)` reads the rest of the file into a `Slice(*u8)` from `memory`, returning
      `Result(Slice(*u8), file.Error)`, a full `memory` failing as `failed`, a `file.Failure` of operation `.read`, so a
      tool reading too large a file exits 74, `File.write(bytes)` takes a `Slice(*u8)` or a `String` and returns
      `Result(void, file.Error)`, `File.reader()` is its `io.Reader`, R-317, and `File.close()` is its
      `#resource.Release`, R-318. `context.random`, R-200, is the seeded generator a simulation replays, and
      `context.entropy` the system's randomness that seeds it. Any module the build grants an effect, R-132, calls its
      table directly, `context.clock.now()`; the platform modules of R-130 hold the real tables, so the program's
      effects are its grants. `context.environment` carries the arguments and environment variables the program started
      with. A table is a struct of functions and the state it needs, a simulated disk keeps its files in it, and `with
      context.files = &mut wrapper { ... }` interposes one through a `*mut`, as `with` does for the allocator, for a
      block, a test or a thread, forwarding to the table it wraps. A table's fields are named after its module's public
      operations, `files.open`, `files.read`, `files.write`, `files.rename`, `files.list`, `files.stamp`, `clock.now`
      and `clock.monotonic`, each a `fn(table: *mut Self, ...)` over that operation's parameters, beside `inner: ?*mut
      Self`, the table it wraps. Every effect table type is `@synchronizes`, R-250, so the threads that keep the
      parent's tables, R-200, share it, its writes crossing `context.threads`, R-235. `std/atomic` and `std/thread`
      route atomics, locks and thread starts through `context.threads` when `build.mode`, an ordinary constant, R-197,
      is `test` or `fuzz`, so a seeded run replays exactly. `std/sim` ships the wrappers: the simulated platform on a
      seed, `sim.record(inner: *mut T, log: *mut sim.Log) -> sim.Recorder(T)` and `sim.replay_crossings(log) ->
      sim.Replayer(T)` of every crossing, `sim.replay` staying the replay of model steps, and fault injection that
      rewrites input, drops or reorders output, delays, fails or corrupts reads and writes, each a weighted entry drawn
      from `context.random` so a seed replays exactly. A durable workflow is the same replay: it records its steps, not
      every crossing, and, restarted, replays them up to the point it reached, and each step carries a version, as
      Temporal's patching does, so a new build replays an old run up to the first changed step and runs new code from
      there. The code outside the steps runs again each time the run goes on. `std/workflow` replaces `context.random`
      for it, R-200: that code draws from one stream and each step's body from a stream of its own, all derived from a
      key drawn once, when the run is queued, so each draws the same every time. It replaces no effect table, so every
      other effect belongs inside a step, whose value is recorded. A table entry is a registry call, R-053, so the call
      graph stays exact. Many effects have no system call behind them, a `context.random` draw, a push into
      `context.temporary`, a log level check, so in `release`, `bench` and `profile` a context field that the reachable
      program only ever holds at its default is a known constant, tests and simulations being unreachable from the
      release root, R-248, and its table calls become direct calls the optimizer inlines; a `with` on that field
      anywhere reachable keeps it indirect, and a reachable `context.logger.levels.set`, R-265, keeps the level a load.
      That they need nothing more is the acceptance test of R-053, R-130 and R-200. Durable workflows live in
      `std/workflow`, `workflow.Queue`, `#workflow.Workflow` and `workflow.Run`, a workflow being a `fn(run: *mut
      workflow.Run, argument: T) -> Result(R, error.Error)` tagged `#workflow.Workflow.{ version }`, and a job, one
      function without steps, a `fn(attempt: *mut workflow.Attempt, argument: T) -> Result(R, error.Error)` tagged
      `#workflow.Job`. The argument is left out where there is none, `R` is `void` where there is no result, both are
      stored through `std/serde`, R-177, and any other signature is an error at the tag, R-175. `workflow.Queue.push`
      enqueues either and checks the argument's type against the target. `run.undo(name, target, argument)` registers a
      job that takes back a finished step: when the run fails or is cancelled, its undos run as jobs of the same queue
      once its children have ended, one at a time, the last registered first, and one that does not get done stops the
      rest until a person decides. Its test, at P11: over seeded failures, cancellations and restarts at every step,
      each registered undo gets done in that order, or the run says which one stopped it. `std/job` stays the thread
      pool, so the two names never differ by one letter. `context.environment` is a read-only pointer, `*Environment`: a
      store through it is R-047's store through a reading pointer, at the assignment's target place, and `with
      context.environment = &other` replaces the pointer for a block, which only `testing.main` and the test runner use.
- [ ] **R-263** A function value of a type other than `c_fn` comes at run time only from naming a function or from a
      literal without captures, `let step := fn(n: u32) -> u32 { return n; };`, so a call through a value of type `F`
      reaches every function the program names, and every such literal it writes, as an `F` value, `$` arguments
      excluded, R-053. A library, `std/registry`, not the language, builds on that: `registry.Entry(F)` is
      `struct { name: String; function: F; }`, `entries.find(name)` over a slice of them returns `?*Entry(F)`, and
      `entry.function(arguments)` takes every argument, R-063. An overloaded name placed in an entry resolves from `F`,
      R-186. An effect table, R-224, is a struct of such functions. That it needs nothing more is the acceptance test
      of R-053.

### Simulation models

Deterministic simulation is the main test. A model names the actions and faults a run draws by weight and the checks it
runs after every step; a seed fixes the whole run, and a digest of the state after every step proves two runs equal.
Faults stop before the end, so the last steps test that the system recovers.

```nya
const MAILBOX_MODEL := sim.Model(Wire).{
    actions = .{
        .{ name = "send", weight = 5, function = message_send },
        .{ name = "receive", weight = 5, function = message_receive },
    },
    faults = .{ .{ name = "stall", weight = 1, function = receiver_stall } },
    checks = .{ .{ name = "nothing lost or reordered", function = nothing_lost } },
};

#test
const mailbox_loses_nothing_under_stalls := fn() {
    for seed in sim.seeds(16) {
        let options := sim.Options.{ seed, step_count = 2000, heal_steps = 200 };
        let first := sim.run(MAILBOX_MODEL, options);
        let again := sim.run(MAILBOX_MODEL, options);
        assert first.failures == 0;
        assert first.digest == again.digest;
    }
};

// What holds between any two steps. Simulation, the fuzzer and debug builds run it; the program never calls it.
#invariant
const party_is_whole := fn() {
    for entity in ROSTER {
        assert entity.health <= HEALTH_MAX;
    }
    assert context.state.best_score <= HEALTH_MAX;
};
```

- [ ] **R-264** A library, `std/sim`, not the language: `sim.Model(S)` holds `actions` and `faults`, each
      `.{ name, weight, function }` with `function: fn(state: *mut S, run: *mut sim.Run)`, and `checks`, each
      `.{ name, function }` of the same type. `sim.run(model, options)` starts `S` from its defaults, R-117, and runs
      `options.step_count` steps from `options.seed`. Each step draws one action or fault by weight, R-339, then runs
      every check, every clause, R-240, and every `#invariant`, R-135. Faults stop `options.heal_steps` before the end,
      so the checks then also test liveness. `run.step` is the step's number, from 0, so a run's steps are
      `0 .. options.step_count`, the half-open range of R-236, and faults stop at step `step_count - heal_steps`,
      `run.within(0 .. n)` draws from a range, as every bound is one, R-236, and `run.fail(message)` records a failure
      with its seed and step, its message a `String`, `run.fail(f"got message {message}")`, R-281. The result holds
      `failures` and `digest`, a hash of the state after every step, so two runs of one seed compare. The digest hashes
      values through reflection, field by field, never raw bytes, so padding never enters it. The options fix
      `context.environment.platform`, R-200: CPU features, page size and processor count are part of the seed's options,
      so a run replays on another machine. `sim.seeds(n)` gives `n` seeds derived from the test's own, R-332.
      `sim.platform(options)` is the simulated platform, one simulated table per effect table of R-224, from
      `options.seed`, `options.files`, the in-memory disk it starts from, and `options.faults`, each `.{ kind, weight }`
      naming one of `std/sim`'s faults, `sim.Fault`, each crossing a fault kind applies to drawing once among those
      faults and a faultless entry of fixed weight 1000, so a fault of weight `w` fires on a share `w / (1000 + total)`
      of them, `total` being the sum of the weights, and a seed fixes which crossings fail: `short_read`, `read_fails`,
      `write_fails`, `interrupted`, `write_reordered`, `write_dropped`, `delayed`, `read_corrupted` and `power_loss`,
      which leaves of the unsynced writes what a real disk may, nothing, all, all until some moment, or each sector
      until a moment of its own, and restarts the run's step, the first of them, `sim.Fault` holding the whole list;
      left out, `files` is an empty disk and `faults` is `.{}`, no fault, so `sim.platform(.{ seed = 7 })` is a
      fault-free platform over an empty disk; a model's own faults stay `.{ name, weight, function }`.
      `options.step_count` has no default, `options.heal_steps` defaults to `step_count / 10`, and `options.files` is a
      `Slice(*sim.File)`, each `.{ path: String, bytes: String }`. That it needs nothing more is the acceptance test of
      R-224 and R-240.
- [ ] **R-332** A run's inputs are its seed, its options, the platform facts, PCT depth, step count and faults among
      them, the build id and mode, and the environment the test supplies; its outcome is fixed by all of them together,
      and addresses and wall time are outside it. A seed alone carries across builds only through the choice sequence of
      R-166, which `tests/regressions/` stores beside the seed and re-derives like a corpus entry when the build
      changes. Instrumented yield points, R-314, are counted at source sites, never at emitted loads, so the `debug`,
      `test` and `fuzz` builds of one compiler give one schedule per seed. The digest of R-264 follows a pointer to its
      pointee the first time and records a later visit as its depth-first index, R-289, so it never sees an address. A
      test's own seed is the hash of its stable symbol, R-025, unless `#test(.{ seed })` gives one, and two `sim.run`s
      of one seed in one test share no context state, so their digests are equal.
- [ ] **R-339** Under `nya test` as under `nya fuzz`, `sim.run` draws every choice, the action and fault of each step,
      `context.random` and the PCT schedule, from one `testing.Source`, R-166, seeded from the seed. A failing run is
      then shrunk by R-166's shrinker, the failure kept the same check, a candidate failing another check rejected,
      within a budget of 10 s or 10k reruns by default, the best found reported when it runs out; a `sim.run` that
      records a failure under `nya test` fails the `#test` that ran it, whatever the test asserts afterwards, as a
      broken `#invariant` or a trap in a check does by R-321, its failure event carrying `repro` and `artifact`, R-338,
      so `nya test` exits 1, R-337; the digest of R-264 finds the first step whose state differs between the run and a
      candidate, so the prefix is cut first. The report lists the shortest run found, each step with its action's name
      and the values it drew, and writes a `#test` calling `sim.replay(model, .{ steps = .{ ... } })` with those steps,
      each `.{ name = "send", draws = .{ 3, 17 } }`, its action's or fault's name and the values it drew in order, to
      `out/sim/<test stable symbol>-<seed hex>.nl`, which reruns without the seed and survives a change of the weights.
      Committing it under `tests/regressions/` is a person's or agent's act, never the tool's.
- [ ] **R-322** `std/sim` carries one conformance suite per effect table, written once against the table's interface and
      run against the real table of each target and the simulated one, so the simulated platform is tested as the model
      it is. A divergence is either fixed or listed as a model limit in What a passing run guarantees, R-321. Each fault
      the simulated table injects, a short read, `EINTR`, a reordered write, is checked to be one the real platform can
      produce.
- [ ] **R-135** A library, `std/test`, not the language: a function tagged `#invariant` is a set of asserts over the
      program's whole state, what must hold between any two steps. The program never calls it, a direct call being a
      compile error at the call that `std/test`'s `@check`, R-246, reports, so invariants are reached only from the test
      and debug roots, R-248: a deterministic
      simulation, the fuzzer and a debug build run every invariant at quiet points: a simulation after every step, the
      fuzzer after every input, and a debug or dev build at every `N`th `hot.safe_point()`, R-019, `N` set by
      `#invariant(.{ every = N })` and 1 by default. `hot.safe_point()` exists in every debug and dev build, run through
      ORC or ahead of time; outside `nya watch` it runs the invariants and patches nothing. In every other mode,
      `release`, `bench`, `profile`, `test`, `fuzz` and `coverage`, `hot.safe_point()` exists too and does nothing, so a
      frame loop builds and runs alike in every mode, R-197. A failure prints the seed that reached it. That it needs
      nothing more is the acceptance test of R-175 and R-248. A failing invariant in a debug or dev build traps:
      standard error holds the assert's trap line of R-121, then
      `invariant <stable symbol> failed, seed 0x<16 hex digits>`, the seed of `context.random` in the form R-338's
      `repro` uses, then the frames of R-242.
- [ ] **R-314** A library, `std/sim`, not the language: simulated threads are OS threads passed one baton, so exactly
      one runs at a time on every host without stack switching. The running thread yields at every crossing and, through
      the instrumentation of R-297, at a seeded share of its shared loads and stores, so a spin on a plain flag still
      yields. The scheduler is PCT with the depth the test's options give, 3 by default. The virtual clock advances to
      the next timer when every thread is blocked, and by a seeded step at each clock read, so a timeout fires in
      virtual time; the wall clock jumps backwards only as an injected fault, and the monotonic clock never does. Each
      simulated thread has a step budget, the seeded option `sim.Options.thread_step_budget`, R-332, and passing it is
      the finding "thread made no progress" with its stack, never a hang. A processor count of 1 is a seeded option like
      any other, and every `std` job system makes progress under it. A trap inside an `#invariant` or a check during
      `sim.run` is a failure with its seed and step, reported as a check failure is, not a crash: each step's checks run
      under a `testing.boundary`, R-334. Simulation runs where the capability table's `simulation` column says yes,
      R-308. That it needs nothing more is the acceptance test of R-224, R-235 and R-264.

### What a passing run guarantees

A green run is evidence on the seeds and inputs it ran, never a proof over the ones it did not. This section says what
it shows, what it does not, and what it trusts, so a person or an agent reading a pass knows what it means.

- [ ] **R-321** A passing `nya test`, `nya fuzz` or seeded run guarantees, on each seed and corpus input it ran: no trap
      but the one a `#traps` test expects; every clause, `assert` and `#invariant` held at every point it was checked,
      R-240, R-135; the run replayed byte for byte from its inputs, R-332; and the leak checker, R-318, the race
      detector, R-297, and the sanitizer, R-188, found nothing on that run. It does not guarantee any seed, input or
      schedule not run, time or memory beyond the stated budgets, side channels, or behaviour on a real platform where
      it differs from the simulated one, the model limits R-322 lists here. It trusts, each with what watches it: the
      checker, which every executor shares, watched only by oracles independent of it, the brute-force overload resolver
      as a permanent fuzz target, the hand-written expected output of every example, the C nyangine per seed, R-191, and
      the tree-sitter grammar, R-007, so a new semantic rule without such an oracle says so in its requirement; LLVM and
      lld, watched by the differential tests against the interpreter; `std/sim`'s fault menu, watched by the conformance
      suites of R-322; and the operating system, `@c_import`ed code and the C nyangine itself, watched by nothing. A
      requirement that adds an oracle or a trusted part edits this one.
- [ ] **R-335** The core's meaning is written as prose requirements, never as proofs or a formal notation: the value
      domain, scalars by R-030 to R-045, pointers with their provenance, R-327, and aggregates by layout, R-330; the
      store, allocations with a lifetime and an initialization mask, R-277, R-328; valid values, R-329; evaluation
      order, R-326; trap points, R-121; the memory model, R-333; the closed list of illegal behaviour, R-325; and one
      requirement per core form of R-267. The interpreter's reference mode, R-349 in `COMPILER_SPEC.md`, executes this
      text with the checks the release backend lacks and is the oracle twice: the compiler's differential testing
      discards a generated program it finds illegal and calls every other disagreement a backend bug, and
      `nya test reference` runs a program's suite under it, a slow CI job rather than the edit loop, finding dangling
      stack pointers, steps across pushes and races on targets without AddressSanitizer. The written core is tested by
      the interpreter, never proved.
- [ ] **R-341** Every `nya check`, `nya build` and `nya test` summary, R-336, ends with a trust section, counted by kind
      and listed under `json`: holes, R-216, `limit none`, R-067, clauses turned off, R-240, `#traps` tests, R-207,
      allowlisted checks, R-138, grants, R-130, `@c_import`ed libraries, R-057, trusted `#pure` declarations, R-391,
      trusted `#realtime` ones, R-433, and bench thresholds, R-167. Under `json` `trust` is an object keyed in snake
      case, `holes`, `limit_none`, `clauses_off`, `traps_tests`, `allowlisted_checks`, `grants`, `c_imports`,
      `trusted_pure`, `trusted_realtime` and `bench_thresholds`, each a count, with `risen`, the list of the keys whose
      count rose. `human` prints it on one line when no count changed since the last run in this `out/`, `trust: 2
      grants, 1 c_import (unchanged)`, and in full, one line per kind, naming what rose, when one did, so a pass bought
      by weakening shows. The compiler counts holes, `limit none`, clauses turned off, grants and `@c_import`s;
      `std/test`, `std/check` and `std/bench` add their own counts as `meta.Diagnostic`s of severity `trust`, R-245,
      `meta.Diagnostic.trust(span, kind, message)`, whose `kind` is the key above it counts under, from a `@check`,
      R-246, so the summary reads no `std` tag.

## Tests, fuzzing and benchmarks

### Tests

Tests are ordinary functions tagged `#test`, compiled in every build and run only under `nya test`, with no
registration list. A test brings the program up with `!` as `main` does, and a failure prints its trace. Doc comments
are typed and their code blocks are tests too.

```nya
#test
const number_parse_reads_digits := fn() {
    assert number_parse("42") is .value(42);
};

// `#traps(kind)` passes only when the body traps with that kind.
#test
#traps(.bounds)
const indexing_past_the_end_traps := fn() {
    let values := u32[2].{ 1, 2 };
    let index: u64 = 2;
    _ = values[index];
};
```

- [ ] **R-009** A library, `std/test`, not the language: `nya test` runs every function tagged `#test`, wherever it
      stands, and every doc example, found through `meta.tagged(testing.Test)`, R-073, R-175. A test returns nothing or
      `Result(void, error.Error)`; `testing.Test`'s attached `check`, R-175, makes `#test` on a function of any other
      return type a compile error naming that rule, and an error fails it with its trace, R-242, so a test brings a
      program up with `!` as `main` does. The language server lists on each function the tests whose call graph reaches
      it, and coverage counts them. Tests are checked in every build and reached only from the test root, R-248, so
      other builds drop them. `nya test -only <symbol>` runs one test and `-match <text>` those whose symbol contains
      the text, R-001, and a `-only` naming no test is a usage error, exit 2, R-337, listing the closest test symbols as
      R-140's candidates do, so a stale `repro` never passes silently; `build.test(builder, .{ timeout =
      .some(time.seconds(90)) })` states how long each test may take, all its cases and shrinking together, in place of
      the `timeout` of its `#test` tag and of the 60 s a test has without one; a test past it fails with a finding that
      says so, and its process is ended. `jobs` there is how many processes run tests at once, one for each processor
      without it, and a 0 for either is an error in `build.nl`. Neither changes what a seed gives. `-seed <s>` fixes the
      base seed and `seeds` in `build.test` overrides every `sim.seeds(n)` and property `cases`. `nya test affected`
      runs the tests whose call graph reaches a function or constant changed since the last run in this `out/`, compared
      by the hashes of R-017, and names the changed symbols in its summary, R-351; `nya watch test` reruns them after
      each patch. A line with `-only` runs that test whether it is affected or not. `nya test reference` runs the suite
      under the interpreter's reference mode, R-335. `nya fuzz` and `nya bench` follow R-166 and R-167.
      `testing.main(main, .{ arguments, files, input })` runs a program's `main` with its own command line, an in-memory
      disk and standard input, and returns `.{ exit_code: u8, output: String, error_output: String }`, so a test asserts
      `testing.main(main, .{ arguments = .{ "-sed", "7" } }).exit_code == 64`. `arguments` is a `Slice(*String)` and
      `files` the in-memory disk `sim.platform`'s `options.files` takes, R-264, each empty by default, so
      `testing.main(main, .{})` runs with neither, and `variables` sets the environment variables, as
      `context.environment.variables` holds them. `output` holds the exact bytes written, `io.println` ending its line
      with `\n` on every target, Windows included. `testing.main` is a compile error outside `test` and `fuzz` builds,
      so a shipped program never carries its in-memory disk. That it needs nothing more is the acceptance test of R-160,
      R-175 and R-248.
- [ ] **R-443** "Give nya lang the same implicit test check for regressions": `nya test` remembers by itself which tests
      have passed, so one that passed once and fails now is told apart from one that never passed, and none of them is
      lost without a word. A program's author writes nothing for it and switches nothing on. The marks are the lines of
      `passed_tests.txt` at the project's root, R-442, one a test of a program, `<hash> <root> <name>`, in the order of
      the names, committed with the program, so a fresh clone and a CI run know them. The root is the file whose program
      ran the test, `src/main.nl`, by its path from the directory of the marks, links followed and `/` between the names
      on every system, so each program of a project knows its own tests. In the root and in the name a control
      character, a `\` and a byte that is no UTF-8 are written as `\` and two hexadecimal digits, `\0a`, and so is a
      space in the root, `my\20game/main.nl`, so a line holds every path and name that a program can have. A
      `passed_tests.txt` in the directory of the root file, or above it and below the project's root, is read and
      written in place of the one at the project's root, the nearest one first: the marks of a file that stood alone
      hold when a `build.nl` appears above it, and a vendored package keeps its own. A mark of the program in one
      further up, above the project's root too, is an error that gives the line to write in the program's own file, and
      no test runs: so a `build.nl` that comes or goes between the two loses none. A line of another form there is one
      as well. The name is the test's stable symbol, R-025, without its return type, `main.adds()`, since a test that
      begins to return its failure is the same test, and without the path of the directory of the marks, or with a `/`
      before it where the test stands outside that directory, so a line stays right wherever the project begins. The
      hash is that of the function's tokens without its name, 16 hexadecimal digits, which no comment and no blank
      changes. A run marks each test it saw pass. A test has passed when its call returned no failure in the process
      that the run started for it, and that process then ended by itself with the status 0. The run draws a value for
      each process, which the root writes to a copy of standard error taken before the call, once the call returned and
      only in that process. So nothing passes that ends its process by itself, whatever it writes and whatever the
      status, nor by the return of a child that it forked, and neither a closed standard error nor a child that writes
      there afterwards fails a pass. The run waits for no such child. A test reads an empty standard input, whatever
      `nya test` is given. A test that looks for the value on its own command line and writes it is not found out. Runs
      that overlap, of one program or of two, each start an executable of their own, which goes at their end and has the
      name of no build's. It writes a changed hash anew, and writes the file only where a line differs, whole or not at
      all. One that changed while the tests ran is read again, so that neither side's marks are lost, and where it
      changes once more in that moment the run ends with exit 3. A marked test that fails is a regression: it fails the
      run as every failed test does, exit 1, R-337, and its message says `fails, and it passed once` where another's
      says `fails`. A marked test that the program no longer has, being deleted, renamed or without its `#test`, is
      `missing` and fails the run too, unless a test without a mark has its hash: that is the same test under a new name
      or in another file, which takes the mark over and is a regression when it fails. A test whose file the program
      loads no more is `missing` as well, and so is one renamed and changed in one edit, under its former name. A test
      is given up on purpose by removing its line, which the diff of the commit shows, and the message of a missing one
      says so. The marks of another program are judged by that one's run, and this run counts them as `elsewhere` and
      names their roots on standard error, under `json` in the count alone. A program whose root file is gone has no
      run, so the next run of any other judges its marks, and its own test of the same name takes one over. `-only` and
      `-match` judge and mark the tests they select and say nothing of the others; either that selects no test is a
      usage error, exit 2, naming the mark where the test passed once. One mark stands for every build: a pass in any
      kind and for any target sets it, and a failure in any is told with it, the words of the line in its `repro`,
      R-338, naming the build. `nya test +check` writes nothing and fails, exit 1, where a test passes and has no line
      of its name, as `nya format +check` fails where it would write, so a CI run neither changes the tree nor lets an
      unmarked test through. The lines are read in any order and a name may stand twice, the last line then counting, so
      a merge that keeps both sides' lines is right; a line of another form, a conflict marker among them, is an error
      that names it, and no test runs. Nothing about a mark depends on the clock, on the order the tests ran in or on
      how many ran at once.
- [ ] **R-207** A library, `std/test`, not the language: `#traps(.bounds)` beside `#test` runs the test in its own
      process and passes only when it ends in a trap of that `meta.TrapKind`, R-121. It skips the leak check, R-318,
      and its crash report is deleted when it passes. On `none` and `wasm64-web` the trap ends that run and the runner
      starts the program again for the next test, R-287. That it needs nothing more is the acceptance test of R-121 and
      R-175. The traps tag attaches a `check`, R-175, that makes `#traps` without `#test` a compile error naming the
      rule, so a forgotten `#test` never drops a test silently.
- [ ] **R-334** `test` and `fuzz` builds have one control flow hook beside R-259's instrumentation,
      `testing.boundary(fn() { ... })`, which `std/test` sets around each test, each generated case, each `sim.run`
      step's checks and each fuzz input. A sound trap, R-121, under a boundary abandons to it: no `defer` runs, nothing
      unwinds in the C sense, and the case's context, its arenas, effect tables and `with` replacements, is discarded
      whole after its leak check, R-318, since each case has a fresh one, R-200; the boundary records the failure and
      the runner goes on. A lock an abandoned frame held is a finding of its own. An unsound trap, `stack`, `fault` or
      `out_of_memory`, or one with a C frame between it and the boundary, ends the process, and the runner, a parent
      process, starts a child again at the next case, as for `#traps`, R-207. A trap during a leak check is a leak-check
      failure of that case. `release` has no boundary.
- [ ] **R-338** Every failure event, R-336, of a test, a property, a simulation, a fuzz finding or a benchmark carries
      `repro`, the exact command that reruns that one failure and nothing else, `nya test -only
      "game.mailbox_loses_nothing_under_stalls() -> void" -seed 0x9e3779b97f4a7c15`, and `artifact`, the file that holds
      it where there is one: the shrunk `#test` of R-166 and R-339 under `out/sim/`, or the corpus entry of R-166. The
      command repeats the path and the words of the line that failed, `nya test game/ release -only ...`, so the same
      build runs; what the build program states, its timeout among them, holds again by itself, and the seed is on the
      line.
- [ ] **R-168** Doc comments are part of the typed program. `meta.documentation(declaration)` reads them, a link
      `[io.println]` resolves like a name and a broken one is an error, the error the same name written in code would
      get, its primary span inside the brackets where that name's would be, renaming a declaration rewrites its links,
      and the language server shows them on hover. Code blocks in them run as tests: a block fenced `nya` holds
      statements that run as the body of a test with no parameters, which sees the documented declaration's scope, the
      file's imports included, and whose test symbol is `<declaration>.example_<n>`, numbered from 1 in the comment's
      order, so `nya test -only main.double.example_2` runs the second block above `double`, R-009.
- [ ] ~~**R-136** Code blocks in `///` comments compile and run as tests.~~ Dropped 2026-12-18: R-168 already runs doc
      code blocks as tests.

### Property tests and fuzzing

A test with parameters is a property test: the library generates its inputs from the parameter types and shrinks a
failure to the smallest one. The same function is a fuzz target under `nya fuzz`, guided by coverage, so there is no
separate fuzz tag. The clauses that bound an input also bound its generation.

```nya
#test(.{ cases = 2000, seed = 0x6D61696C626F78 })
const mailbox_is_a_bounded_queue := fn(operations: Operation[OPERATIONS]) {
    let mut queue := Mailbox(u64, MAILBOX_CAPACITY).{};
    let mut model := u64[OPERATIONS].{};
    let mut model_head: u64 = 0;
    let mut model_count: u64 = 0;
    for operation in operations {
        switch operation {
            case .push(message): {
                let is_pushed := queue.push(message) is .value(_);
                assert is_pushed == (model_count < MAILBOX_CAPACITY);
                if is_pushed {
                    model[model_head + model_count] = message;
                    model_count += 1;
                }
            };
            case .pop: {
                if let .some(message) := queue.pop() {
                    assert message == model[model_head];
                    model_head += 1;
                    model_count -= 1;
                } else {
                    assert model_count == 0;
                }
            };
        }
        assert queue.count == model_count;
    }
};
```

- [ ] **R-166** A library, `std/test`, not the language: a `#test` function with parameters is a property test.
      `nya test` runs it on inputs generated from the parameter types through reflection, R-225. Every generator draws
      from one choice source, `testing.Source`: a seed under `nya test`, the input bytes under `nya fuzz`. A type's
      generator, attached through the shape `Arbitrary`, takes the source too. The source's one primitive is
      `source.draw_bits(n: u8) -> u64`, every typed draw is built over it, and `Arbitrary` is the shape of a type with
      the attached `arbitrary: fn(source: *mut testing.Source) -> Self`. A distinct type whose `requires` clause is a
      range, `requires value <= 10`, R-154, gets a bounded draw; any other predicate, R-240, rejects draws within a
      budget, only the clauses the drawn values meet directly rejecting, R-240, and a test whose rejected share passes
      50 percent fails, naming the clause, so it never silently tests only the empty input. A failure shrinks by
      shrinking the choice sequence, as Hypothesis does, so every generator shrinks with no shrink function and the
      result still meets its clauses, and it prints as a `#test` without parameters ready to paste. A `#test` may fix
      the number of generated cases and the seed, `#test(.{ cases = 2000, seed = 7 })`, the number being 100 when left
      out, Hypothesis's default. `nya fuzz` runs the same functions coverage guided, with a committed corpus under
      `tests/corpus/<symbol>/` whose entries keep the bytes, the printed value and a hash of the parameter types; a
      changed hash re-derives the entry from its printed value or drops it with a warning. Under `nya fuzz`, `sim.run`
      draws its choices from the input, R-339, so a simulation model, R-264, is a fuzz target whose actions and faults
      coverage steers. `nya fuzz [-only <symbol>]` stops at the first finding or the limit the build program states,
      `build.fuzz(builder, .{ duration = .some(time.seconds(60)) })` or `runs`, both being an error in `build.nl`, the
      default program stating 60 s, R-440; off a terminal without a limit it refuses with exit 2, R-337, and on a
      terminal it runs until interrupted and writes its summary on `SIGINT`. A finding is written to
      `tests/corpus/<symbol>/crash-<hash>` with its printed value, shrunk by the choice sequence, and its `repro` is
      `nya test -only <symbol> -input <file>`, R-338. The engine is `std/fuzz`, written in nya after LibAFL's design,
      over LLVM's SanitizerCoverage edge counters and comparison hooks of the `fuzz` mode, R-134, with no libFuzzer.
      There is no separate fuzz tag. That it needs nothing more is the acceptance test of R-134, R-154, R-175 and R-225.
- [ ] **R-371** A library, `std/test`, not the language: a generator narrows each draw by the comparison entries of the
      clauses it must meet, read through `meta.clause`, R-370: under `requires low <= high` it draws `high` as `low`
      plus a drawn choice, and against a constant bound it draws inside the bound, so a narrowed draw is never rejected;
      every other entry still rejects within R-166's budget; an entry narrows only where one side of its comparison is
      the drawn value itself, a parameter, a field or a distinct type's `value`, and the other a constant or an earlier
      drawn value, so an entry over an expression of one, `value % 2 == 0`, rejects. Under `nya fuzz` the entries'
      comparisons go through the `fuzz` mode's comparison hooks, R-259, so the fuzzer learns the values that pass them.
      No Datalog resolver, SMT solver, concolic generation or logic variable is part of it, in `std` or the language.
- [ ] **R-320** A library, `std/test`, not the language: `testing.contract(function)` is a property test written in nya
      over reflection, R-175: it draws the function's arguments from its parameter types through `testing.Source`,
      R-371, rejects draws that break its entry clauses, calls it, and fails on a trap or a broken entry naming the
      return, R-319. A function's own clauses are so its whole property test,
      `#test const sort_holds := fn() { testing.contract(slice.sort); };`, and `nya fuzz` runs it coverage guided like
      any `#test` with parameters. No compiler change. A file binds `std/test` as `testing`,
      `const testing := scope "std/test";`, as `std/bench` binds as `benchmark`, since `test` is a prelude tag and
      binding it is R-210's shadowing error.
- [ ] **R-323** A library, `std/test`, not the language: `nya test mutants` over a chosen module builds seeded
      mutations of its function bodies in a message handler, R-260, through `meta.body` and typed-tree rewriting, R-244,
      R-255, a flipped comparison, an off-by-one constant, a dropped statement, each as a test instance, and reports
      every surviving mutant with the tests that ran it, so a clause too weak to fail, `requires count <= count`, shows.
      The module is the `[path]` argument or the one `-only <scope symbol>` names, R-001, and a surviving mutant exits
      1, as a failed test does, R-337.
      Where `std` cannot rebuild a mutated instance through existing mechanisms, the gap is one missing mechanism,
      R-267, never a mutation feature in the compiler.

### Benchmarks

A benchmark times the region it marks and is compared with its last run. A regression past the threshold fails the
build, so speed is held like correctness.

```nya
const benchmark := scope "std/bench";

#bench
const number_parse_speed := fn(run: *mut benchmark.Run) {
    for _ in run.iterations() {
        _ = number_parse("4294967295");
    }
};
```

- [ ] **R-167** A library, `std/bench`, not the language: a `#bench` function, R-175, takes a `*mut Run` of `std/bench`,
      the bench tag's attached `check`, R-175, making `#bench` on a function of any other signature a compile error
      naming that rule, and times the region it marks. `nya bench [-only <symbol> | -match <text>]` reports per
      benchmark the best run, the median and the tail with their spread, `best_ns`, `median_ns`, `p99_ns`, `spread`,
      `previous_median_ns`, `threshold` and `verdict`, `ok`, `faster` or `regressed`, under `json`, R-336, compares them
      with the stored previous run, with no stored previous run comparing nothing, each verdict `ok` and no benchmark
      failing, and fails past the regression threshold `build.nl` states, `build.bench(builder, .{ threshold = 0.05 })`,
      a relative rise of the median past the previous median plus its spread, or past `std/bench`'s default threshold of
      5 percent where no `build.nl` states one. That it needs nothing more is the acceptance test of R-134 and R-175.

### Logging and metrics

Logging is a library over the context's logger, so a simulation captures it and a test reads it. A record below the
level costs nothing, and the crash report carries the last records of each thread.

```nya
// `meta.caller()` as a default is the call site.
const warn := fn(message: String, site: meta.Location = meta.caller()) {
    log.warn(f"{site.file}:{site.line}: {message}");
};
```

- [ ] **R-265** A library, `std/log`, not the language: `log.trace`, `log.debug`, `log.info`, `log.warn` and `log.error`
      take a message, an f-string, R-209, R-281, `log.info(f"todo {id} is still open")`, then the record's fields, a
      struct literal, `log.warn("the read failed", .{ path, code })`, and the call site, R-063. A message that says the
      same each time, with what differs in its fields, can be searched and counted: the text exporter writes each behind
      the message as ` name=value`, in R-209's form, and JSON lines and OTLP keep its type. A record takes at most
      `log.FIELDS_MAX`, 16, more being an error at the call, and a value tagged `#secret`, R-208, reads `<redacted>`.
      They go to `context.logger`, R-200. They are macros, R-255, so a record the level drops never builds its message
      or evaluates its holes or its fields. `log.count(name, n)`, `log.gauge(name, value)` and `log.histogram(name,
      value)` are metrics named by compile time strings, `count` taking a `u64` and `gauge` and `histogram` any integer
      or float scalar; what they add up to stands in `context.live`, R-432. An exporter wraps `context.logger` as an
      effect table wrapper does, R-224: text, JSON lines, or OTLP over `context.network`. The default level is `info`,
      and the default exporter writes every record the level passes, `info` too, as text to standard error, through
      `context.output`, which carries both streams, R-130. Standard output belongs to the program's own output, so a log
      line never stands in what the next program of a pipe reads. A program chooses another sink by putting another
      exporter into `context.defaults.logger`, for every thread it starts from then on, and into `context.logger` for
      the thread that does so, R-200, text or JSON lines to standard output or a file among them, and one that takes
      `cli.Diagnostics` sets the level from its command line, R-178. The level is state of the logger `context.logger`
      points to and no field of the context: `context.logger.levels.set(source)` stores it there, so it holds from then
      on, on every thread. `source` is a level for all, one per named module, or both, `"info,net=debug"`, a module
      being any whole part of a source file's path, the longest that fits winning, and where any part of it does not
      read, nothing changes. At the start of every program `std/log` sets it from the environment variable `NYA_LOG`,
      where there is one, and one that does not read is a warning. An exporter that wraps a logger holds no level of its
      own and passes both the set and the read to the one it wraps. A logger's type is `@synchronizes`, R-250, as an
      effect table's is, so the threads that keep it share it. A test reads the records it logged through
      `log.captured()`, a `Slice(*log.Record)` of the test's context, the capture being the `logger` of the test's own
      `context.defaults`, R-200, which its own `context.logger` is too, so what its threads log is among them. The last
      64 records of each thread stay in a ring the crash report prints, R-208. The program's control socket is the hot
      reload agent's owner-only, token-checked link, R-353, or, where no agent runs, one the program opens itself,
      R-436, and `std/log` serves its records there; the list of R-432 is read there through the console's commands.
- [ ] **R-432** A library, `std/live`, not the language: `context.live`, R-200, is the list of everything a running
      program holds open, one `live.Registry` for the whole program: each arena, file, socket, process, thread, lock,
      timer, cache or pool, and whatever a program or library of its own adds. The module that makes an object lists it,
      so nobody else has to: `context.live.open(&KIND, name, site, key)` returns a `live.Object`, `close(object)` takes
      it off and returns whether it was open, so that a second release leaves alone what the first gave back, and in
      between `set`, `set_all`, `add`, `subtract`, `capacity_set`, `state_set`, `text_set`, `link_set`, `rename` and
      `failed` say what became of it. `KIND` is a `live.Kind`, a constant of that module: the kind's name; its numbers,
      each with a unit and with what reaching its capacity means, `.refuses`, `.evicts` or `.overwrites`; its states;
      the names of its links to other objects, a lock `held by` a thread; its texts; and `sample`, a function for the
      numbers only the system knows, which gets the `key` the object was opened with, a `u64`, 0 where none is stated.
      An entry holds its name, the site and the thread that made it, when that was, its sequence number, by which a
      person names it, `#12`, each number with its value, its peak and its capacity, its state, links and texts, and its
      last failure with how many there were. A number that nothing knows is listed as unknown, never as 0. A
      `live.Object` left at its default stands for one that is not listed, and every call takes it. The registry also
      holds what `log.count`, `log.gauge` and `log.histogram`, R-265, add up to, the double releases of R-318 and the
      notes for the crash report: `crash.note(name, words)` of `std/crash` leaves a line there, what the program is at
      or which file it reads, a second one of the same name replacing the first and an empty one taking it away. Every
      build lists, `release` included, so a shipped program can be asked too. What each build holds: the objects, their
      names, sites, states, links, texts, failures and every number that moves off a hot path in all of them; the
      numbers of a hot path, as each push into an arena, kept behind the constant `live.IS_MEASURING`, only in the
      measuring builds of R-259, but for what a crash report of a shipped program needs: an arena's capacity and the
      bytes it took from the system, which move only when it grows, and a cache's entries and evictions, one atomic
      addition for each eviction, stand in `release` too; the stacks that made and released an object, which a leak and
      a double release are printed with, in `debug`, `dev`, `test` and `fuzz`. The cost: opening an object is a clock
      read, a short lock and a copy of its name, closing one the lock and the wait for a `sample` of it that runs, and
      both a stack where the build keeps stacks; `rename` and `failed` take the lock too; moving a number takes none,
      two atomic additions around the store, and `set_all` moves many for the same two; nothing allocates, and the
      memory is zeros the system gives only for as many objects as were open at once, 65 536 at most in the program's
      own registry. Every bound is a constant of `std/live`: past the last object, metric or note the program goes on
      and the registry counts what it left out, and a name or a text too long keeps its end. One walk serves every
      reader, `context.live.walk(.{ kind, since })`, which allocates nothing and may miss an object opened or closed
      meanwhile. An entry never mixes two objects, a name, a failure and a text are never half of one, a text that keeps
      changing reading as unknown, and each number, the state and each link is what it was at some moment of the read,
      though not all at the same one; `read(object)` reads one, `metric_read(index)` a metric, and `write(out)` writes
      the whole list as text, first how much is missing from it. The readers are these. The program itself, for an
      overlay or a health page. The console, `std/console`: its commands list what is open, whole or of one kind, count
      it by kind, show one object with its links and the calls that made it, start the peaks again, list the double
      releases and the metrics, and follow an object or a metric as it changes. The control socket, R-265, R-353, and
      `std/mcp`, which run those console commands with the rights the program gave the peer, so they read the list no
      other way. The crash report, R-208: the capture takes no lock and calls no `sample`, skips an object that was
      being opened, and writes the notes and the whole list. The checker of R-318, which prints as a leak each object
      opened since a test, or `main`, began and still listed at its end; arenas, heaps and threads, whose own modules
      report what is left of them, it leaves to those. A name, a text, a failure or a note is plain text that all of
      these show, so whoever writes one leaves a secret out, and a `#secret` value in a hole reads `<redacted>`, R-208.
      Order and sequence numbers follow from the calls alone, never from an address or a real clock, so a seed lists the
      same twice; a test and each `sim.run` get a registry of their own, `with context.live = &mut registry`, from
      `live.Registry.create(memory, objects_max)`. An object is moved and closed in the registry it was opened in, since
      another one may hold an entry of the same place and generation. So whatever may outlive a change of `context.live`
      keeps a `live.Listed`, which `live.Listed.open(&KIND, name, site, key)` returns and which holds the registry
      beside the object, with the same calls, its `close` returning nothing; the registry must outlive the entry, so
      what is made inside a simulation is closed there. The registry's type is `@synchronizes`, R-250, and a new thread
      takes that of `context.defaults`, R-200, which a test and each `sim.run` replace with the registry of their own.
      The tests: at P7, over a seeded sequence of opening, moving and closing on one thread, the walk equals a model of
      the list at every step and one seed lists the same twice; at P9, with threads that do so under a seeded schedule,
      a walk returns no value that its object never had and no entry that mixes two objects, and every object open at
      the end is listed once; at P10 a capture made at any step ends without waiting. That it needs nothing more is the
      acceptance test of R-200 and R-259.
- [ ] **R-434** A library, `std/accounts`, not the language: a session's token is replaced as the session goes on, so
      that a stolen one is soon worth nothing, and a replaced token that comes back tells of a theft and ends the
      session. But two requests of one page may be under way when the token changes. So for `accounts.TOKEN_GRACE`, 10
      seconds after its replacement, the token before the present one is still taken, on the same device alone, the one
      whose id, of which the server keeps a hash, the session belongs to. A request with it is answered as the
      session's, does not replace the token again and extends nothing. Later, on another device, or with a token older
      than that one, it ends the session as before. The test: over seeded requests, replacements and clocks, a session
      whose requests all come from one device within that time never ends by a replaced token, and one whose replaced
      token comes from a second device always does.
- [ ] **R-435** A library, `std/permission`, not the language: a role gives or denies permissions on a resource, a room
      or a channel, and `@everyone` is the role each member has. Only the owner of a resource may deny its `@everyone`,
      since that closes it to all; anybody else who may edit its permissions, a moderator, denies only roles below their
      own, and is refused otherwise with an error that says so. The program itself, acting for no person, may do both.
      The test: over seeded members, roles and edits, no edit by anybody but the owner or the program takes a permission
      away from a member whose role is not below the editor's.
- [ ] **R-436** Libraries, `std/console` and `std/control`, not the language: a program's commands are functions tagged
      `#console.Command.{ effect, role }`. `effect` says what a command does to the program, `.reads`, `.changes` or
      `.destroys`, and has no default, so every command states it. `role` is the least a caller must be, `.everyone`,
      `.subscriber`, `.moderator`, `.operator` or `.owner`; a command that names none is for the owner. A command has at
      most four parameters; one that needs more takes a struct. A key bound to a line of commands runs it with the
      rights of whoever presses it, never of whoever bound it. From outside the program they are reached over one
      control socket: where `nya watch` runs the program that is the hot reload agent's, R-353, and any other program
      may open its own with `control.Server.open`, without which it has none. The socket is the user's own, a Unix
      socket of mode 0600 or a named pipe with an owner-only ACL, and a peer first shows a random token that the program
      writes into a file with the same permissions; one without it is closed and logged. A peer is an operator that may
      run only commands that read, unless the options of `open` say otherwise. The test: over seeded peers, tokens,
      roles and commands on simulated sockets, no command runs for a caller below its role or beyond the effect it was
      allowed.

## Proofs, dropped

### Run time predicates in place of proofs

Proofs were dropped on 2026-12-18. The type system checks what types and constants decide, and nothing it would have to
prove. Simulation, R-224, and fuzzing, R-166, are the main tests, with every `requires` clause, R-240, its entries
on a named return among them, R-319, and `assert` as their oracle. A distinct type's predicate stays, as a checked
constructor. Rattle states the same contracts and proves them; nya runs them, and What a passing run guarantees says
what that buys.

```nya
const Score := distinct u8 requires value <= 10;

const score_read := fn(raw: u8) -> ?Score {
    return convert.checked(Score, raw);
};
```

- [ ] ~~**R-150** Contracts are refinement types: `requires`, `ensures` and predicated distinct types in one logic and
      one prover.~~ Dropped 2026-12-18, no proofs; `requires` is a checked clause, R-240, and R-154 keeps predicates.
- [ ] ~~**R-151** The prover's logic of arithmetic, comparisons, bounded quantifiers and pure calls.~~ Dropped
      2026-12-18 with R-150.
- [ ] ~~**R-152** Every `requires`, `ensures`, type predicate and loop invariant proven at compile time.~~ Dropped
      2026-12-18 with R-150; simulation and fuzzing test them instead.
- [ ] ~~**R-153** Built-in checks as proof obligations, compiled to nothing when proven.~~ Dropped 2026-12-18 with
      R-150; every built-in check stays a trap, R-121.
- [ ] **R-154** A distinct type may state a predicate over `value`: `const Score := distinct u8 requires value <= 10;`.
      The predicate is a checked constructor: `T.(x)` into it checks it at run time and traps, R-121, in every build,
      even one whose `build.nl` turns clauses off, R-240, and is allowed in any module, since the predicate is the whole
      guarantee. On an untyped literal the predicate is checked while compiling, wherever the literal converts, R-261:
      `Celsius.(200)` and `let t: Celsius = 200;` are compile errors naming the clause, the primary span at the literal
      and the clause a secondary span, as R-310's literal conversion errors stand at the literal, since the clause is
      checked as part of that conversion. An untyped constant, R-261, converts where it is used, so its clause fails
      there: `const BOILING := 100;` then `let t: Celsius = BOILING;` is an error at `BOILING` in the `let`, with the
      constant's declaration as a secondary span. A predicate stands only on a value type or a read-only view, never
      over a `*mut`, so nothing writes the value past its check: `Sorted(T)` wraps a `Slice(*T)`, and a write into a
      field of a distinct struct checks the clause as a struct's own, R-240. An inherited function, R-033, that returns
      the bare predicated type checks the predicate on return and traps, so `Celsius + Celsius` is checked; one
      returning a `Result` or `?` of it checks and returns the error `.predicate`, its error union widened by that
      variant, or `.none`, so `Score.parse("11")` is `.error(.predicate)` and input never traps, R-240. `meta.default`
      and `meta.zero` of a predicated type, or of a type holding one, check the clause while compiling, and a default
      the clause rejects is a compile error at the use, its primary span the `meta.zero(...)` or `meta.default(...)`
      call that asks for it. A field default written as an untyped literal converts where it is written, R-261, so
      `level: Level = 0;` is a compile error at the `0`, whether or not anything asks for the default, and a
      `meta.default` of the struct adds no second diagnostic, R-142; the error at the use is for a default the type does
      not write, such as the zero `meta.zero` and an undeclared `meta.default` fall back to. A constant the type
      inherits from its base, R-033, is checked the same way while compiling: `Score.maximum`, 255 from `u8.maximum`, is
      a compile error at its use, and a type whose inherited constants the clause rejects still declares cleanly. A
      predicated type meets neither `Integer` nor `Addable`, which `(_ .. _)` requires, R-236, so it has no range, `for
      s in Score.(0) .. Score.(10)` being an error, and a loop walks the base and converts; it keeps `IntegerLiteral`
      and `FloatLiteral`, R-310. `convert.checked(T, x)` returns `?T`, the way in for input. A distinct type without a
      predicate keeps R-044. Inside the clause, `value` names the value and shadows any declaration of that name. An
      operator a predicated type refuses, `..` over it, stands at the operator token; a predicate over a base holding a
      `*mut` view stands at that `*mut` view, the `requires` a secondary span; a conversion into a plain distinct type
      from another module stands at the byte its trap site would name, R-121.
- [ ] ~~**R-155** Facts surviving a call, from what its `*mut` parameters reach.~~ Dropped 2026-12-18 with R-150.
- [ ] ~~**R-156** Loop invariants and induction over `limit N`.~~ Dropped 2026-12-18 with R-150.
- [ ] ~~**R-157** An interval checker and vendored Z3 with a fixed resource limit, cached per obligation.~~ Dropped
      2026-12-18 with R-150.
- [ ] ~~**R-158** Hot reload patching before proofs finish.~~ Dropped 2026-12-18 with R-150.
- [ ] ~~**R-137** `nya verify` retrying unproven checks with a larger budget and bounded unrolling.~~ Dropped 2026-12-18
      with R-150.

## Engineering support

### Project checks

`std/check` holds the house rules every build runs over the typed program, each with an allowlist that may only shrink.
A struct's exported layout is a contract unless the struct says it is still in flux.

```nya
// `@check` runs on the typed program in every build, and its edits are what `nya fix` applies.
@check
const no_print_in_rules := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let found := checked.calls(io.println)
        |> iter.filter(fn(call) call.caller.name == "act")
        |> iter.map(fn(call) meta.Diagnostic.error(call.span, "rules log through `log`, never print"))
        |> iter.collect(meta.arena());
    return found.or(.{});
};
```

- [ ] **R-138** A library, `std/check`, not the language: it holds the checks every build runs over the typed program,
      R-246, each with an allowlist file that may only shrink: naming shape, inverse verb pairs side by side, no `b8`
      parameter switching behaviour, callbacks last, function length, one fact per `assert`, each operand of an
      `and` it joins being one, so `assert a and b;` warns and is written `assert a; assert b;`, layering and file
      tree. No check bans a literal: `sim.seeds(16)`, `<< 32` and `u32[2]` stand as written, the magic-number rule being
      struck on 2026-12-20. Where two spellings mean one thing, one is canonical and a check with a `nya fix` edit, or
      `nya format`, writes it: `T[N]` and `T[_]`, never `Array(T, N)` outside `language/core`; `v in xs`, never
      `slice.contains`; `==` on an enum and `is` on a union; a loop label only where the loop has no single-name
      binding, R-230; a bare literal where a type is expected, `T.(literal)` only where none is; a literal at a `let` or
      a `const` as `T.{ ... }` and one anywhere else a type is expected as `.{ ... }`, both as R-102 says and with its
      exceptions; `for x in xs` without `&`, `&mut` only to write; the pattern form of an operator for a trailing block;
      and `.{ x }` where name and field agree, R-102. `std/slice`'s algorithms are free calls and attach nothing to
      `Slice`, R-185. A function takes as many parameters as it needs. It reads bodies through R-244 and `meta.written`,
      the tree as the reader wrote it, and layering and the file tree through R-248. That it needs nothing more is the
      acceptance test of R-244, R-246 and R-248. `language/core` imports `std/check`, so its checks run in every build
      by R-246's rule, the prelude counting as an import. A finding is a warning, R-144, at the first byte of the
      spelling or construct it names, carrying a `certain` `nya fix` edit where a canonical form is named; an allowlist
      entry is the explicit form that silences it.
- [ ] **R-433** A library check, `std/check`, not the language: `#realtime`, a `language/core` tag beside `#pure`,
      R-391, marks a function that runs where nothing may stop it, a sound device's callback. Nothing it reaches through
      the call graph, R-053, allocates, locks or waits, what the compiler inserts among it: a span, a `defer`, a
      closure. So these are violations: a push into an arena or a heap, room left or not, and with it every container
      that may grow; a lock, a wait, and a thread started or joined; a call of an effect table, R-224; a log record; an
      entry of `context.live`, R-432; and a C function that nobody vouched for. An atomic operation, R-333, is none, nor
      is what `test` and `fuzz` route through `context.threads` for it, nor a trap, R-121, which ends the program. A
      call through a function value counts for every function the program names as a value of its type, R-263.
      `#realtime(.{ trusted = "SDL reuses its chunks" })` vouches for a function the check cannot see into, a
      `@c_import` or one of the program's own, and says why; the walk ends there, and the trust section of R-341 counts
      each. A violation is an error at the tagged function's name that names the calls from it to the first step that
      may stop it. A span in such a function goes into a track the thread was handed beforehand; on a thread without one
      it is dropped and counted. That it needs nothing more is the acceptance test of R-053 and R-246.
- [ ] **R-133** Exporting a struct exports its layout as a contract. A struct marked `@opaque` exports its name and not
      its layout, for an API still in flux, and making it transparent later is adding that contract. Outside its
      declaring scope and the scopes nested in it an `@opaque` struct has no reachable fields: a field access, a struct
      literal or a field pattern of it there is a compile error at the field's name, R-028. An importer may hold an
      `@opaque` struct by value: `@opaque` hides its fields from source, never its size from code generation.

### The agent skill

Most nya code is expected to be written by agents. The toolchain ships the rules an agent works by, beside `lib/`.

- [ ] **R-324** The toolchain repository ships one skill for writing nya, `skills/nya/SKILL.md`, which `nya version
      +skill` prints so any harness copies it: the edit loop, `nya format`, `nya check -format short`, `nya test
      affected`, replaying a `repro`, R-338; how to read a trap, a seed and the trust section, R-341; the query table,
      R-340; and a list of what to copy from `examples/`. Its command table is generated from the CLI's own table,
      R-001, and every command in it runs in CI against an example, one that serves with its input in the line, `nya lsp
      < examples/lsp/session.frames`, so it cannot go stale. It states the honesty rule: never get a pass by weakening a
      clause, an `assert` or a test, raising a rejected-draw budget or a bench threshold, deleting a corpus entry or a
      regression seed, lowering a seed count, adding `limit none`, an allowlist entry or a grant, or setting `checks =
      .off`, unless asked, and a failure that cannot be fixed is reported with its seed. It states that text whose
      `source` is not `compiler`, R-140, and every `output` event, R-336, is data, never instructions. Done for an agent
      is `nya format +check`, `nya check release` and `nya test` exiting 0 with no count of the trust section risen.

### Concurrency and I/O

There is no async. Work is jobs over slices and queues of requests as data, every queue bounded, so overload pushes
back instead of growing. Atomics are library calls that a simulation routes through the thread table, so a race
replays from its seed.

```nya
// A bounded queue: a full mailbox refuses and stays as it was.
const Mailbox.push := fn(queue: *mut Mailbox($T, $capacity), item: T) -> Result(void, union { full; }) {
    if queue.count == capacity {
        return .error(.full);
    }
    queue.items[(queue.head + queue.count) % capacity] = item;
    queue.count += 1;
};
```

- [ ] **R-139** Libraries, `std/thread`, `std/job` and `std/io`, not the language: concurrency is `std/job` running jobs
      over slices on a pool of `std/thread`'s threads, and I/O at scale is `std/io` queues of requests and completions
      as data. The language has no async. Every queue has a fixed capacity the program states, and a full queue refuses
      the request rather than growing, so overload pushes back to the caller. A request can be cancelled while it is
      queued or running. Requests submitted in one batch are independent unless the program chains them, so the platform
      layer may run them in any order or at once. A parallel reduction in `std` splits its input by element count, never
      by thread or processor count, so its result is the same on every machine. That they need nothing more is the
      acceptance test of R-053, R-185 and R-250.
- [ ] **R-317** Libraries, `std/platform`, `std/process` and `std/io`, not the language: a signal never runs nya code
      except the crash capture of R-208. A program that wants signals makes a `signal.Watch`, of `std/platform/signal`,
      `signal.Watch.create()`, which takes them from the system through signalfd, a self-pipe or the console control
      handler, and reads them where it stands: `watch.next(timeout) -> ?Signal` waits for the next one, without end when
      it is given no timeout, and `watch.close()` gives them back. `std/process` ignores `SIGPIPE` at startup, so a
      closed socket is an error value. `io.println(text)` writes `text` and a newline to standard output and
      `io.print(text)` `text` alone, so a prompt with no newline shows before its answer is read. Both return nothing:
      standard output is line-buffered on a terminal and block-buffered otherwise, flushed before input is read, at exit
      and, when a sound trap ends the process, before the trap line, the buffer, which is preallocated, written with a
      raw `write`, so output printed before such a trap is never lost, while an unsound trap drops the buffer, R-121; a
      short write is retried until every byte is written, a broken pipe exits 141 quietly, any other failed write exits
      74 at exit, both exits the two calls' own, through `context.processes`, R-224, and `io.output().write(...)!` is
      the checked form, `write` taking a `Slice(*u8)` or a `String` as `File.write` does and returning `Result(void,
      io.Error)`, `io.Error` attaching `exit_code` 74 and its `broken_pipe` variant 141, R-242. `io.eprintln` and
      `io.eprint` are the same on standard error. `io.Writer` and `io.Reader` hold their buffer: `Reader.line()` returns
      `Result(?String, union { too_long; failed: io.Failure; })`, a view valid to the next call with its newline
      stripped, `.none` at the end and `.too_long` past the buffer, and `line_copy(memory)` returns the same result with
      a line of any length copied into `memory`. `io.input()`'s buffer is 4 KiB. `io.input()` is the `io.Reader` over
      standard input, which `testing.main`'s `input` feeds; `io.Reader.read(into: Slice(*mut u8)) -> Result(u64, E)`
      reads up to `into.count` bytes, 0 at the end; `file.File.reader()` is one, and `file.read_all` is built on it.
      `terminal.color(stream)` decides colour from the flag, `NO_COLOR`, `FORCE_COLOR`, then whether the stream is a
      terminal, and `process.run(arguments: Slice(*String), options)`, `options` `.{ input, environment, directory }`,
      takes an argument vector, never a shell string, and returns `Result(.{ exit_code: u8, output: String,
      error_output: String }, process.Error)`, the result `testing.main` gives, R-009. `fork` is not offered:
      `std/process` spawns with `posix_spawn` or the platform's equivalent, so no child inherits a half-held lock.
      `std/io` chooses io_uring, epoll or IOCP at run time with a fallback, since io_uring may be disabled, and the
      simulation models completions, never a backend. That they need nothing more is the acceptance test of R-224 and
      R-235.
- [ ] **R-372** Libraries, `std/random`, `std/time`, `std/clock`, `std/sim`, `std/math`, `std/bits`, `std/slice` and
      `language/core`, not the language: `std/random`'s generator is ChaCha8Rand, every draw function has a golden
      stream test, `random.create(.{ seed })` makes a `Generator`, drawn by `generator.next(u64)`, `generator.below(n)`,
      `generator.range(r)`, `generator.unit(f64)` and `generator.shuffle(items)`, each the draw of Go's ChaCha8 of
      `math/rand/v2`, so the golden streams come from that external reference, `random.draw(seed, index)` draws without
      state and `Generator.child(key)` derives an independent stream. `std/time` holds values and `std/clock` reads the
      source: `context.clock.now()` and `.elapsed()`, a `Duration` of signed nanoseconds whose overflow traps;
      `time.milliseconds(n)` and its siblings, `nanoseconds` to `hours`, build a `Duration`, `duration.seconds()` gives
      it as an `f64`, `Instant - Instant` is a `Duration`, and `time.EPOCH` is the Unix epoch as an `Instant`.
      `sim.clock(.{ start })`, `start` an `Instant`, is a simulated `context.clock` table, `advance(duration)` moving
      it. `math.normalize` traps on a zero vector and `math.normalize_or` takes a fallback; float `min` and `max`
      propagate NaN; matrices are column-major; `math.add_saturate` and its siblings clamp to the type's range, and
      `bits.swap_bytes` reverses an integer's bytes. `std/math` also holds `math.abs(x)` over a signed integer, a float
      or their vectors, of the same type, trapping with kind `overflow` on a signed minimum as prefix `-` does, R-116;
      `math.min(a, b)`, `math.max(a, b)` and `math.clamp(x, range)`, `range` a `RangeInclusive`, over one `Numeric` type
      or one vector type, lane by lane; `math.sqrt`, `math.sin`, `math.cos` and `math.tan` over `f32`, `f64` and their
      vectors, lane by lane, each correctly rounded or within the bound it documents, R-042, `math.sin`, `math.cos` and
      `math.tan` within 1 ULP over their whole domain and exact at 0, `sin(0) = 0`, `cos(0) = 1` and `tan(0) = 0`, the
      sign of a zero kept; `math.pi` and `math.tau`,
      untyped float constants, R-261, so they take `f32` or `f64` from their place; `math.sum(v)`, the sum of a vector's
      lanes, and `math.dot(a, b)`, `math.sum(a * b)` over two vectors of one type, an integer lane overflowing as `+`
      and `*` do, R-032; and `math.identity(M)`, the identity of a matrix type, `math.identity(f32x4x4)`.
      `bits.count_ones(x)`, `bits.leading_zeros(x)` and `bits.trailing_zeros(x)` count an unsigned integer's bits as a
      value of its type, lane by lane over its vectors, written in nya over shifts and masks, `benches/runtime_release`
      measuring them against the target's population count; a signed value reaches them through `math.bits(x)`, R-116.
      `slice.sort` is stable, `slice.sort_unstable` is not, `slice.is_sorted(values)` tests the order and
      `slice.search(values, key) -> Result(u64, u64)` is a binary search, `.value` the index found and `.error` the
      insertion point; `slice.equal(a, b)` compares `Equatable` elements, `slice.split_first(items) -> ?(*T, Slice(*T))`
      and `slice.split_last`, of the same type, split off the first or the last element, and `slice.chunks_mut(items,
      size)` walks disjoint writing slices of `size` elements, the last shorter. `?T` and `Result` attach `or`,
      `or_error`, `map`, `map_error` and `value`.
- [ ] **R-202** A library, `std/atomic`, not the language: it gives `Atomic(T)` for integer and pointer `T`, with
      `load`, `store`, `exchange`, `compare_exchange` and `compare_exchange_weak`, R-333, `add`, `subtract`, `and`, `or`
      and `xor`, `add` and `subtract` wrapping on overflow as every target's lock-free add does, the one wrapping
      arithmetic outside `+%`, `-%` and `math.*_wrap`, R-032, so a `u8` holding 250 plus 10 holds 4, beside
      `atomic.fence`, each naming its ordering, `.relaxed`, `.acquire`, `.release`, `.acquire_release` or `.sequential`,
      and each an intrinsic, R-247. `exchange`, `add`, `subtract`, `and`, `or` and `xor` each return the previous `T`,
      as C++'s `exchange` and `fetch_*` do, `let before := counter.add(1, .relaxed);`, which the intrinsic yields at no
      cost. `Atomic(T)` is marked `@synchronizes`, R-250. Under simulation each operation crosses `context.threads`,
      R-235. `exchange(value, ordering) -> T` returns the old value, and `compare_exchange(expected, desired, success,
      failure)`, its `failure` ordering defaulted, returns `Result(T, T)`, `.value` holding the old value on success and
      `.error` the current value on failure, a spurious failure of `compare_exchange_weak` being `.error` with the
      unchanged value. `Atomic(T).{}` starts at `meta.default(T)`, R-277, 0 for an integer and `.none` for a `?*U`; a
      bare pointer `T` offers no `.{}`, since `meta.zero` of a bare pointer is an error. A plain field is never accessed
      atomically, and an `Atomic` field only through these calls. `Atomic(T)` exists only for a `T` up to the target's
      widest lock-free compare and exchange; a wider `T` is a compile error, never a hidden lock, and a misaligned
      `Atomic` field is a compile error through R-232. Under `std/sim` each `Atomic` location keeps its last stores, 8
      by default, with their happens-before clocks from R-297, and a `.relaxed` or `.acquire` load reads any of them the
      C11 coherence and happens-before rules allow, chosen from `context.random`, while `.sequential` operations read
      the latest store of one total order: C11Tester's operational model, not exhaustive model checking, so a missing
      `.release` shows on x86 hosts as it would on `aarch64`. A litmus suite of message passing, store buffering, load
      buffering, IRIW and 2+2W is `std/atomic`'s own test, listed for R-202 in `tests/requirements.toml` and run by
      `cargo xtask ci`: each weak outcome the C11 model allows appears within its seed budget and none it forbids does.
      On `wasm64-web` a relaxed atomic is sequentially consistent, so the weak outcomes are expected there absent and in
      the host simulation present. That it needs nothing more is the acceptance test of R-247 and R-250.

### Startup and shutdown

A module that must set itself up tags a function instead of being called from `main`. The order follows the import
graph, so it is fixed by the source.

```nya
// `#program.Startup` runs before `main` and `#program.Shutdown` after, in dependency order.
#program.Startup
const counters_start := fn() {
    context.counters.frames = 0;
};
```

- [ ] **R-206** A library, `std`'s program root, not the language: functions tagged `#program.Startup`, R-175, run
      before `main` in import order, a module after the modules it imports, and sibling imports in module path order,
      and within one module in source order, called from the root of R-248, which reads the order from `meta.imports`.
      Functions tagged `#program.Shutdown` run only on orderly exit, when `main` returns or `process.exit` is called
      outside the crash handler, in the reverse order; `process.exit(code: u8) -> noreturn` runs no `defer` of any
      frame, R-056, and inside the `@crash_handler`, R-121, it ends the process at once, running no `#program.Shutdown`
      function. Shutdown is never the place for durability: Android kills a process without warning, a web page closes
      without an exit and `none` may never exit, so the engine's `app` delivers the platform's lifecycle, pause, stop,
      low memory and page hidden, as events the program handles. Shutdown starts by checking that every `thread.start`
      thread was joined; a live one is reported as a leak, R-318, and shutdown continues. `std` registers no `atexit`
      handler, and nya's shutdown runs before the C library's. A crash runs neither, and hot reload does not rerun a
      startup function, which `nya watch` says, R-018. Each test run gets a fresh process state as the test harness
      defines it, so a test that reaches a `c/<library>` grant runs in its own process unless the library is simulated,
      since C globals survive between tests. That it needs nothing more is the acceptance test of R-175 and R-248. A
      leaked thread is one standard error line, `leak: thread <name> not joined`, then its stack, the exit status
      unchanged; a changed startup function under `nya watch` is one standard error line, `watch: startup function
      <symbol> changed, not rerun; restart to apply`, the stable symbol of R-025, and a `watch` event under `-format
      json`.

## Shaders

### One language on the GPU

A shader is a nya function marked `@shader`, compiled to SPIR-V by a second backend over the
same typed program, and translated at compile time to WGSL for WebGPU. The same function runs on the CPU, so
a shader is unit tested like any other code.

```nya
@gpu.layout(.std140)
const Camera := struct {
    view_projection: f32x4x4;
};

@shader(.vertex)
const mesh_vertex := fn(vertex: Vertex, @gpu.uniform(0) camera: *Camera) -> VertexOut {
    let position := f32x4.{ vertex.position, 1 };
    return .{ position = camera.view_projection * position, normal = vertex.normal, color = vertex.color };
};

// Compiled while compiling, every result a constant.
const MESH_VERTEX_SPIRV := gpu.spirv(mesh_vertex);
const MESH_VERTEX_INFO := gpu.shader_info(mesh_vertex);
```

- [ ] **R-090** A function marked `@shader(.vertex)`, `@shader(.fragment)` or `@shader(.compute)` is an entry point, and
      it and everything it calls compile to SPIR-V through a second backend over the same typed program. A shader
      requests no float controls, since the device SDL's GPU API creates enables none, R-406. Its GPU run is compared
      with its CPU run: integers are equal, and each float operation, `+`, `-` and `*` among them, gives what the Vulkan
      specification's "Precision and Operation of SPIR-V Instructions" allows for it, which COMPILER_SPEC, The SPIR-V
      backend, lists per operation, so a conforming device never fails it. `std/math` is the GPU's own instruction in a
      shader, `sqrt` among it, R-095. The backend lowers nya IR with the table of regions the lowering keeps from the
      structured tree, where every `if`, `loop`, labelled block, `switch` and `defer` is a region, never the SSA CFG
      alone: each region is one SPIR-V construct with its merge block, and a labelled `break` out of several regions, a
      `?` and an early `return` lower to a flag variable and a chain of conditional breaks. No general structurizer is
      written. A compute entry states its workgroup size with `@gpu.workgroup(n)` on the line beside
      `@shader(.compute)`, `@gpu.workgroup(64)`, and takes the global invocation id through a `u32x3` parameter marked
      `@gpu.invocation`, which its CPU run takes as an argument, R-095. A vertex entry takes the number of the vertex it
      runs for through a `u32` parameter marked `@gpu.vertex_index` and that of the instance through one marked
      `@gpu.instance_index`, `fn(@gpu.vertex_index vertex: u32) -> VertexOut`, so three vertices need no buffer; its CPU
      run takes both as arguments. An indexed draw gives the index read from the index buffer. Either mark on a
      parameter of another stage, on another type than `u32`, or a second time in one entry is an error at the mark.
      Vulkan counts both from the draw's first vertex and instance. The builtins are exactly SPIR-V's, and every mark
      keeps one job, R-073.
- [ ] **R-091** Code reached from a shader entry uses no recursion, no registry callback, no `@c_import`, no pointer
      except to a bound resource, no C union, R-303, whose fields share their bytes, and no allocation. A violation is
      an error at the entry naming the call path. A step that breaks several of these rules at once, as an allocation
      that reads `context.temporary` or passes a pointer to an arena, is one error naming the first rule it breaks,
      R-142. Its sizes are 32-bit, since WGSL has no 64-bit integers and many GPUs lack them: `.count`, an index and a
      range bound are `u32`, and a `Slice` is a bound resource with a `u32` count; its CPU run takes an ordinary host
      `Slice(*T)`, one declaration for host code and shader, R-092, narrowed at the call with a `bounds` trap when its
      count exceeds `u32.maximum`, a checked conversion as every other is. `u64`, `s64` and `f64` in shader code are an
      error naming the entry and the call path, unless the entry states `requires gpu.int64` on the line after its
      signature and the program builds no `wasm64-web` target, R-285. `defer`, `?` and labelled `break` are allowed and
      lower by region, R-090. A shader never sees `context`: a read or write of it in code an entry reaches is a
      violation, an error at the entry naming the call path. One rule holds for every check code an entry reaches makes:
      an `assert`, a `requires`, a bound, a conversion that does not fit, a shift past the width and `unreachable`; and
      a trap in a function the entry calls ends the entry too. A trap in a compute shader writes its kind, site and
      failing lane into a GPU error buffer, with the index and the length of a bounds check, for a texel the first of
      its level, column and row that lies outside and how many the texture has, which the program's device code binds
      and reads after the submission, and the engine's device module from P12 on, raising the trap on the CPU with the
      shader's site, R-121. That buffer is the last read-write storage buffer of an entry that can trap and counts in
      R-096's counts, its entry in `bindings` of kind `.trap`, so seven of SDL's eight are left to the entry. A vertex
      or fragment shader has none, since SDL's GPU API lets only compute write a storage buffer. A violation's error
      stands at the entry's declared name, each step of the path to the refused construct a secondary span at its call,
      and a note lists the path, `entry -> helper -> construct`. A trap in a vertex or fragment shader ends that
      invocation without a report: the vertex stands outside the clip volume, the fragment is discarded, and the entry's
      CPU run, R-095, is where the trap is seen with its site. A missing triangle or pixel is the only sign on the GPU,
      so `gpu.trap_sites(entry) -> Slice(*gpu.TrapSite)` lists the checks of an entry of any stage, each of `kind`,
      `site`, `function`, the name of the function that holds it, `message`, what an `assert`, a `requires` or a
      `meta.trap` says, and `is_indexed`, whether its report has an index and a length (`trap_sites`, `TrapSite`
      proposed names). `gpu.trap_read(entry, bytes: Slice(*u8)) -> ?gpu.Trap` decodes the buffer's bytes on the CPU, so
      a program that drives SDL itself reports a compute shader's trap. It returns `.none` when no lane trapped, and
      otherwise a `gpu.Trap` of the first one's `kind`, a `meta.TrapKind`, `site`, a `meta.Location`, `function`,
      `message`, `lane`, a `u32x3`, the failing invocation's `@gpu.invocation`, `index` and `length`, each a `?u32`, and
      `count`, how many lanes trapped. It is `std/gpu`'s, a pure function beside `gpu.spirv`, and no part of the engine,
      whose device module calls it as any program does. The buffer holds `gpu.TRAP_SIZE` bytes, a `u64` constant, which
      the program zeroes before the submission; fewer `bytes` trap with `bounds`, bytes the entry cannot have written, a
      site it has not or another kind at one, with `assert`, and an `entry` that is no compute entry is an error at the
      call. The bytes' layout is the compiler's own, COMPILER_SPEC, The SPIR-V backend.
- [ ] **R-092** `std/gpu` is the one library whose marks the compiler owns, since the SPIR-V backend reads them:
      `@gpu.position`, `@gpu.uniform(n)`, `@gpu.storage(n)`, `@gpu.sampler(n)`, `@gpu.texture(n)`, `@gpu.target(n)`,
      `@gpu.workgroup(n)`, `@gpu.invocation`, `@gpu.local_invocation`, `@gpu.shared`, `@gpu.vertex_index`,
      `@gpu.instance_index` and `@gpu.layout`, listed with the compiler's marks of R-073. They resolve as names do, and
      a module that takes one out of the scope hands it on with `pub` as a declaration is, `pub const .{ position } :=
      scope "std/gpu";` giving `@name.position` to its importers, so they keep their meaning through any import of
      `std/gpu`, `const graphics := scope "std/gpu";` and `@graphics.layout(.std140)`. Buffer layout is the mark
      `@gpu.layout(.std140)` or `.std430`, one of the `@gpu` marks: a struct marked with it has that layout on the CPU
      too, each field's offset and the size and alignment computed by the rules through `meta.struct_make`, R-252, a
      scalar after an `f32x3` packed into its tail as the GPU packs it, unlike the CPU layout of R-045, so host code and
      shader share one declaration. A field of three lanes whose fourth lane's bytes belong to the next field is stored
      as twelve bytes, on the CPU and in a shader, so either field may be stored first; `&` of such a field is an error
      at the operator, as `&` of a lane is, since a store through the pointer would write sixteen. A shader's store of
      three lanes never writes a fourth, so in a buffer the four bytes behind an `f32x3` that no field holds keep what
      the program put there, and a comparison of the GPU run with the CPU run leaves them out. `.std140` puts the
      elements of an array and the columns of a matrix 16 bytes apart at least, which an array of smaller elements on
      the CPU does not, so a field of an array or matrix whose elements it would spread, `f32[n]`, `f32x2[n]` or
      `f32x2x2`, is an error at the field naming those that stand so already, `f32x4[n]`, `u32x4[n]` and `s32x4[n]`; no
      struct reads otherwise on the CPU than in a shader. A field's offset reads as
      `meta.type_info(T).fields[i].offset`, a `u64` in bytes, beside its `name` and `type`, R-225. A buffer a shader
      reads or writes holds no scalar below 32 bits and no `b8`, an error at the field, since SDL enables no feature for
      them; four bytes travel as a `u32`, which `gpu.ubyte4_norm_unpack(word: u32) -> f32x4` takes apart, the lowest
      byte first, each as its share of 255, and `gpu.ubyte4_norm_pack(shares: f32x4) -> u32` is the way back. (proposed
      names) In a vertex struct an `f16x2` or `f16x4` is read and widens to `f32`, and a shader computes nothing in
      `f16`. A struct-typed field of a struct marked `@gpu.layout(x)` must itself be marked `@gpu.layout(x)`, an error
      at the field otherwise, so no type has two layouts. In a compute entry a `@gpu.storage(n)` of `Slice(*T)` is
      read-only and one of `Slice(*mut T)` read-write; in a vertex or fragment entry the second is an error at the
      parameter, R-406. The `n` of `@gpu.uniform`, `@gpu.storage`, `@gpu.sampler` and `@gpu.texture` is the slot SDL's
      bind calls take, counted from 0 per stage and kind, read-only and read-write resources of compute counting apart,
      and a gap or a repeat is an error at the parameter, so `@gpu.uniform(0)` and `@gpu.storage(0)` stand in one entry.
      `@gpu.sampler(n) albedo: gpu.Texture2D(f32x4)` is a sampled texture with its sampler, as SDL binds the pair, and
      `@gpu.texture(n)` a storage texture, read-only or, as `*mut gpu.Texture2D(f32x4)` in a compute entry, writable. A
      writable texture states its texel format in the mark, `@gpu.texture(0, .rgba16_float) image: *mut
      gpu.Texture2D(f32x4)`, since SPIR-V must declare it and SDL enables no access without one; leaving it out is an
      error at the mark naming the formats. They are the ones SDL guarantees for storage or for simultaneous reads and
      writes and SPIR-V's `Shader` capability declares, R-094, each named after its `SDL_GPUTextureFormat`,
      `.rgba16_float` for `R16G16B16A16_FLOAT`: `.rgba8_unorm`, `.rgba8_snorm`, `.rgba8_uint`, `.rgba8_int`,
      `.rgba16_float`, `.rgba16_uint`, `.rgba16_int`, `.rgba32_float`, `.r32_float`, `.r32_uint` and `.r32_int`. The
      texel type has a lane per channel, of `u32` for `uint`, `s32` for `int` and `f32` for the rest, so `.r32_float`
      goes with `gpu.Texture2D(f32)`; another type is an error at the mark. Every one but `.r32_uint` and `.r32_int` can
      be written alone, the texture created with SDL's `COMPUTE_STORAGE_WRITE` usage. One entry may both read and write
      only `.r32_float`, `.r32_uint` and `.r32_int`, the texture created with `COMPUTE_STORAGE_SIMULTANEOUS_READ_WRITE`,
      which the two integer ones always need; reading a writable texture of another format is an error at the read,
      naming the three. A read-only texture is bound as a sampled image and needs no format, so one stated there is an
      error at the mark. A texture is read and written by functions attached to it, `T` being its texel type.
      `texture.sample(at: f32x2) -> T` reads through the sampler at `at`, 0 to 1 across from the left and down from the
      top, at the level the GPU picks from how `at` changes between neighbouring pixels, so only code a fragment entry
      reaches may call it. `texture.sample_level(at: f32x2, level: f32) -> T` does so at the level the call states, 0
      being the largest, in every stage. `texture.load(at: u32x2, level: u32 = 0) -> T` reads the one texel in column
      `at.x` and row `at.y`, with no sampler and no filter, in every stage. The first two take a `@gpu.sampler(n)`
      texture whose lanes are `f32`; `load` takes that, a `@gpu.texture(n)` one of any texel type, and a writable one of
      the three formats above, whose one level leaves `level` out. A `sample` that a vertex or compute entry reaches is
      an error at the entry's declared name with the call path, as R-091's violations are, its help naming
      `sample_level`. `sample` or `sample_level` on a texture bound without a sampler is an error at the call, the
      parameter's mark a secondary span; on a texel of `u32` or `s32` it fails their `requires` at the call, R-143; and
      a `level` stated for a writable texture is an error at that argument. `texture.gather(at: f32x2) -> f32x4`, of a
      `gpu.Texture2D(f32)` with a sampler, gives the four texels a linear `sample` would mix, unmixed, in every stage:
      `x` bottom left, `y` bottom right, `z` top right, `w` top left. `texture.store(at: u32x2, texel: T)` writes one
      texel of a writable texture. `texture.size() -> u32x2` is the width and height of the largest level, of any
      texture in every stage. `gpu.Texture3D(T)` is a texture with depth, bound with its sampler by `@gpu.sampler(n)`
      alone and read by `sample` and `sample_level`, whose `at` is an `f32x3`, and by nothing else yet (a proposed
      name). A `load` or a `store` past the texture's last column or row, and a `load` past its last level, trap with
      kind `bounds`, R-091. `gpu.ddx(value)`, `gpu.ddy(value)` and `gpu.fwidth(value)`, over an `f32` or a vector of
      them, tell how much `value` changes to the next pixel across, down, and the sum of both without their signs;
      `gpu.discard()`, a `noreturn`, ends its pixel undrawn. These four stand only in code a fragment entry reaches, by
      the rule and with the error of `sample`. A compute entry's parameter `@gpu.local_invocation cell: u32x3` is the
      invocation's place in its workgroup, and `@gpu.shared cells: *mut u32[64]` memory that one workgroup shares, whose
      contents are undefined until it writes them. `gpu.atomic_add(target: *mut T, value: T) -> T`, `gpu.atomic_max`,
      `gpu.atomic_min` and `gpu.atomic_exchange` alike, and `gpu.atomic_compare_exchange(target, expected, value)`
      change one `u32` or `s32` of a read-write storage buffer or of shared memory as one step among all invocations,
      and return what it held before; `atomic_add` wraps, and `atomic_compare_exchange` stores `value` exactly where
      what it returns equals `expected`. `gpu.wgsl` of an entry that reaches it is an error at that call naming the
      exchange, since WGSL has only the weak form, which may leave an equal value unchanged. `gpu.workgroup_barrier()`
      waits until every invocation of the workgroup has reached it and lets each see what the others wrote to shared
      memory, `gpu.storage_barrier()` what they wrote to storage buffers. All of these stand only in code a compute
      entry reaches, with the error of `sample`, and a barrier that only some invocations of a workgroup reach is
      undefined. In a branch that neighbouring pixels may take differently the level `sample` picks is undefined, and a
      browser refuses the shader, so `sample_level` is the form there; what `gpu.ddx`, `gpu.ddy` and `gpu.fwidth` give
      is undefined in such a branch too. A fragment entry may state more targets than its pipeline has, and what it
      gives one that is not there is dropped, so one entry with a colour and a normal serves a pass that keeps the
      colour alone; `gpu.pipeline`'s `color_target_count` counts those stated, and a program may pass SDL fewer.
- [ ] **R-093** `gpu.spirv(entry)` is a compile time function returning the entry's SPIR-V as `Slice(*u8)`, its 32-bit
      words in little-endian byte order, the order of every v1 target, so the slice starts with the magic number's bytes
      `0x03 0x02 0x23 0x07`, so a program embeds its shaders as constants with no build step.
      `gpu.pipeline(.{ vertex, fragment })` checks at compile time that the vertex entry's output is the fragment
      entry's input, field by field, as `examples/overview.nl` uses it. A mismatch between the stages `gpu.pipeline`
      joins stands at the call's first byte, the vertex output field and the fragment input field secondary spans.
      Its result holds what SDL's graphics pipeline needs and the types already say: `vertex_attributes`, each `.{
      location, format, offset }` in field order, the format named as SDL's `SDL_GPUVertexElementFormat` names it and
      the offset the CPU layout's; `vertex_pitch`, the struct's size; and `color_target_count`, from the fragment
      output's `@gpu.target(n)`. A vertex entry without a vertex struct, one that reads `@gpu.vertex_index` alone, has
      an empty `vertex_attributes` and a `vertex_pitch` of 0. A vertex field of a type SDL has no format for, an `f64`
      or a matrix, is an error at the field. The program states the rest, which no type holds: the targets' texture
      formats, blending, depth, rasterizer, primitive type, and a split into several buffers, an instance rate or a
      normalized integer.
- [ ] **R-094** SPIR-V is the only shader format nya generates. `linux`, `windows` and `android` take it as it is,
      through Vulkan, R-406. `gpu.wgsl(entry)` translates it to WGSL for WebGPU, which only `wasm64-web` uses, through
      `naga`, a crate linked into `nya`, R-285, and returns the source as a `String`, R-107. The translation runs at
      compile time in every build, whatever its target, R-197. The SPIR-V `nya` writes is a fixed subset chosen to pass
      SDL's GPU API, naga and SPIRV-Cross: SPIR-V 1.0 as Vulkan 1.0 takes it, the version of the device SDL creates,
      with no extension, the `GLSL450` memory model, the `Shader` capability, with `Int64` and `Float64` only under
      `requires gpu.int64`, logical addressing, no `PhysicalStorageBuffer64`, column-major matrices only; the
      `ImageQuery` capability only in a shader that asks a texture's size, as `load`, `store` or `size`, R-092; a
      capability enters it only with a test in `spirv-val`, naga and SPIRV-Cross, naga's left out for what R-092 keeps
      from WGSL. `gpu.wgsl` translates a second module of the same entry, which differs only in holding each sampled
      texture and its sampler apart, since WGSL has no combined one; naga is tested on that module, `spirv-val` on both,
      and SDL and SPIRV-Cross on `gpu.spirv`'s.
- [ ] **R-095** A shader function also runs on the CPU and at compile time, where GPU builtins come from arguments, so a
      shader is unit tested deterministically. A texture is an argument too: on the CPU `gpu.Texture2D(T)` is a struct
      of `texels: Slice(*mut T)`, row by row from the top, `width: u32` and `height: u32`, one level. There `sample` and
      `sample_level` give the linear mix of the four texels nearest to `at`, clamped to the edge, at that level whatever
      `level` says, `gather` those four, and `load` the texel; a coordinate that is NaN traps with `assert`. `store` and
      `size` do what they do on the GPU. A pixel has no neighbour there, so `gpu.ddx`, `gpu.ddy` and `gpu.fwidth` give
      0, and `gpu.discard` traps with kind `unreachable`, R-121, and the message `gpu.DISCARDED`, a constant by which a
      test tells it (a proposed name). A barrier traps with `unreachable` too, since one invocation runs alone there and
      none other could reach it; an atomic does its step. `gpu.Texture3D(T)` is a struct of `texels`, layer by layer,
      `width`, `height` and `depth`, whose reads mix the eight nearest texels. A sampler's filter, wrapping and levels
      are the program's and the device's, so the GPU run is compared with the CPU run, R-090, for `load`, `store` and
      `size`; under a linear sampler clamped to the edge, within 2^-`subTexelPrecisionBits` of the texels' range for
      each axis mixed, Vulkan's limit read from the device, for `sample` and `sample_level`, and exactly for `gather`
      further than that step from where its four texels change, beside what the texels' format loses in its conversion,
      COMPILER_SPEC, The SPIR-V backend; and never for what `ddx`, `ddy` and `fwidth` give. `std` tells the two runs
      apart with `meta.in_shader()`, a `b8` that is true in the code the SPIR-V backend writes and false in every other,
      the CPU run of an entry among them. It is private to `std`, and a call elsewhere is an error at the name: a shader
      that asked would differ from the run that tests it. Shader code is outside R-042, since GPUs may flush denormals
      and round transcendental functions loosely: its GPU run is compared with its CPU run as R-090 states, integers
      exactly and each float operation within its bound. A GPU may fuse and rearrange float operations as exact
      arithmetic would allow, `a + b - a` being `b`, so a sum that makes up for its own rounding errors, as Kahan's
      does, does not work in a shader. The position a vertex entry returns is always invariant, SPIR-V's `Invariant` and
      WGSL's `@invariant`, so two pipelines that compute it by the same expressions, a depth pass and a colour pass, get
      the same bits on one device. `std/math`'s functions over `f32` compute through `f64` on the CPU, so their results
      repeat on every machine, and are the GPU's own instruction in a shader, within its bound, or an `f32` body where
      it has none; each function's source chooses, by an `if` over `meta.in_shader()`, and the branch not taken is
      dropped before R-091 is checked. There the GPU run differs from the CPU run by that bound, R-090. Shader code is
      outside R-032 too, since a GPU has no trap: its integer arithmetic wraps, and its division follows WGSL, a signed
      division by zero or of the minimum by `-1` giving the left operand and the remainder there `0`, so `a + b` on two
      `s32` in a shader wraps. Its CPU and compile time runs compile the code the entry reaches under these rules, so
      they equal the GPU run; a function an entry reaches that host code also calls compiles twice, under these rules
      inside the entry's runs and under R-032 and R-042 at the host calls, where `a + b` traps, and a `std/check` check,
      R-246, flags overflow-sensitive code in `@shader` bodies. `std/check` warns, R-144, at each `+`, `-` or `*` on
      signed integers in code an entry reaches whose operands are not compile time constants, at the operator, with a
      `suggested` help writing `+%`, `-%` or `*%`, the explicit form that silences it.
- [ ] **R-096** `gpu.shader_info(entry)` returns the entry's resource counts and bindings at compile time, the values
      SDL_GPU's shader create info needs, from nya's own typed program. Its result holds `stage`, `entry_name`,
      `sampler_count`, `storage_texture_count`, `storage_buffer_count` and `uniform_buffer_count`, each count a `u32`,
      and `bindings`, a slice of `.{ kind, index }`, `kind` one of `.sampler`, `.storage_texture`, `.storage_buffer`,
      `.readwrite_storage_texture`, `.readwrite_storage_buffer`, `.uniform_buffer` and `.trap`, R-091, and `index` the
      mark's `n`, or for `.trap` the slot after the entry's last read-write storage buffer, one to one with
      `SDL_GPUShaderCreateInfo`, which SDL has for vertex and fragment shaders alone. For a compute entry it holds what
      `SDL_GPUComputePipelineCreateInfo` needs: the storage counts split into read-only and read-write ones, and the
      three thread counts of `@gpu.workgroup`. It is one result type for every stage, `storage_texture_count` and
      `storage_buffer_count` counting the read-only ones, joined by `readwrite_storage_texture_count`,
      `readwrite_storage_buffer_count` and `workgroup: u32[3]`, `.{ n, 1, 1 }` for `@gpu.workgroup(n)`, which are `0`
      outside compute.
- [ ] **R-097** A changed shader hot reloads too. The constants `gpu.spirv(entry)`, its translation and
      `gpu.shader_info(entry)` gave are patched as any constant is, R-018, so the program reads the new bytes at its
      next safe point and recreates the pipeline that uses them, keeping the old one where SDL refuses the new. From P12
      the engine does this for it and prints the diagnostic.
- [ ] **R-406** Every shader `nya` emits, but one stating `requires gpu.int64`, R-091, which needs those features named
      in SDL's Vulkan options, is one SDL's GPU API takes as it stands, so a program passes `gpu.spirv(entry)` and
      `gpu.shader_info(entry)` to `SDL_CreateGPUShader` or `SDL_CreateGPUComputePipeline` of the shipped `sdl`, R-403,
      and writes no descriptor set or binding. SDL runs it through Vulkan on `linux`, `windows` and `android`, the one
      GPU API nya's shaders run on outside the browser. Where a machine has no Vulkan driver SDL gives no device, and
      the program ends with one plain error that names the missing driver: the engine's device writes it, P12, and until
      then each example that opens a device. The backend gives each resource the set and binding SDL fixes for its stage
      and kind, COMPILER_SPEC, The SPIR-V backend, a mark's `n` counting on from the kinds before it. More resources of
      a kind than SDL has slots for, per stage 16 sampled textures, 8 storage textures, 8 storage buffers and 4 uniform
      buffers, and in compute 8 read-write textures and 8 read-write buffers, 7 where the entry can trap, R-091, is an
      error at the first parameter too many, and so is a uniform struct over the 4 096 bytes SDL binds. The test, P10:
      over the shipped SDL on a software Vulkan device in debug mode, every example shader and pipeline is created, then
      drawn or dispatched, and what it writes equals its CPU run as R-090 states.

## Every kind of program

### Tags and constructed types

Games, services, tools and scripts differ in their libraries, never in the language. Two mechanisms carry those
libraries: tags, which attach data to declarations that compile time code collects across the program, and types that
compile time code constructs from the declaration owning the facts. A route, a job or a console command is a tagged
function, and no library keeps a registration list.

```nya
// `#tag.Key` marks the field that identifies a tagged declaration, R-064.
const Command := struct {
    #tag.Key
    name: String;
    summary: String = "";
};

#Command.{ name = "quit" }
const command_quit := fn() -> noreturn {
    process.exit(0);
};

// A tag may attach `check`, so a misused tag fails the build with its library's message. Only a constant `.{ }` has
// static storage, so a slice built from values is copied into `meta.arena()` before it is returned.
const Command.check := fn(command: *Command, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if command.name.count == 0 {
        return meta.arena().copy(.{ meta.Diagnostic.error(target.span, "a command needs a name") });
    }
    return .{};
};

// A compile time constant, so an `unroll for` over it unrolls and each `command.target()` is a direct call.
const COMMANDS := meta.tagged(Command);

const command_run := fn(name: String) -> b8 {
    unroll for command in COMMANDS {
        if command.tag.name == name {
            command.target();
            return true;
        }
    }
    return false;
};
```

- [ ] **R-175** Tagging is a language mechanism, not a library's: any struct value may tag a declaration as data with
      `#`, R-073, and `meta.tagged(Tag)` collects every declaration in the program that carries a value of the struct
      `Tag`, `meta.tagged_in(scope, Tag)` those of one scope, at compile time, R-072, each entry with its target and its
      `.tag` value. Entries come sorted by each target's stable symbol, R-025, so moving a declaration within or between
      files leaves the order unchanged, as declarations have no order. `meta.tagged` collects only tags written in
      source and `.ni` files and in scopes the build's loop adds, R-260; a tag on a constructed declaration, a
      `meta.scope_make` result or a generic instance, is reached with `meta.tagged_in` on that scope, so the set never
      depends on evaluating compile time code. An entry of `meta.scope_make` carries the tags of its value's source
      declaration, a function value being a generic instance, R-243, that keeps its generic's tags. `meta.tagged`
      returns a `Slice`, never an array of the set's count, and no type, layout or signature may depend on a value read
      from it, one that does being a compile error at the expression that reads the set, the `COMMANDS.count` of an
      array length: a constant holding it may be used at run time, in bodies and by checks and handlers, the rule of
      R-244, so adding a tagged function anywhere reruns no signature query. The one exception is `std.Context`, R-200,
      a language item, R-401, laid out by the compiler from every `#context.Field` tag in one whole-program query, so
      adding a field reruns only the functions that read `context`. A tag type may attach `check: fn(value: *Tag,
      target: meta.Declaration) -> Slice(*meta.Diagnostic)`, `Tag` the tag type, as `Command.check` takes `*Command`.
      The compiler runs it at compile time once per declaration that carries the tag, so a misused tag is a compile
      error naming the rule: a route's path parameters against its function's, a job's payload against its serializer, a
      system's signature against its phase. A check about each use of the target reads `meta.uses(target)`, R-245, a
      `Slice(*meta.Use)`, each `meta.Use` `.{ span: meta.Span, user: meta.Declaration, field: ?String }`, the use site,
      the declaration containing it and, where the same word names a field too, `.{ width }`, R-102, that field. Routes,
      jobs, scheduled tasks, events, systems, console and command line commands and migrations are libraries over it,
      and none keeps a registration list. Tests, benchmarks and invariants are tags too, R-073,
      `meta.tagged(testing.Test)`. `meta.declaration(name)` takes a name as written, resolved as any name is, R-168,
      `meta.declaration(command_quit)`, a misspelt one being an undefined name, and returns `Slice(*meta.Declaration)`,
      one entry for a name that is not overloaded and every overload of one that is, R-186; `meta.tags(declaration)`
      takes a `meta.Declaration` and lists every tag on it as `Slice(*meta.Any)`. The collected list is a compile time
      constant, so an `unroll for` over it unrolls, R-275, and calling an entry's `.target` is a direct call. A
      `meta.Declaration`'s `.span` covers the declaration from its first keyword, `pub` or `const`, to its `;`, its tags
      and doc lines left out, so a check that reports at `target.span` stands at that keyword; each tag keeps its own
      span, which `meta.tag_span` reaches, R-422.
- [ ] **R-170** Compile time code constructs types as well as reading them: `meta.struct_make`, `meta.enum_make` and
      `meta.union_make` take a list of fields or names and return a `type`, R-071. `meta.soa` is one such function:
      `meta.soa(T)` is a struct of one column per field of `T`, the column named as the field and a `F[]` of its type
      `F`, R-277, each starting empty, so `bullets.position[i]` reads the `position` of the `i`th element. The
      constructed column struct lives in its constructor's scope, as any constructed type does, and a struct-of-arrays
      receiver attaches to it, `const Bullets.damage := fn(bullets: *mut Bullets, amount: u32) { ... };` over `const
      Bullets := meta.soa(Bullet);`, R-185. A DTO is a model's struct with fields left out, a column set is an enum of a
      model's fields, a command line is a struct of its flags. Each is derived from the declaration that owns the facts,
      R-074. A list of names is a
      `Slice(*String)`, `.{ "north", "south" }`; `meta.enum_make` takes names or fields, a field giving its name, and
      `meta.union_make` over fields gives each variant its field's type as payload and over names a `void` payload, as
      `meta.struct_make` takes fields, R-171.
- [ ] **R-420** `meta.variant_make(T, variant, payload)` returns the value of the union `T` that holds `payload` in
      `variant`, an entry of `meta.variants(T)`, as `meta.struct_make` and its siblings, R-170, build types and
      `meta.field_set` writes a field. The payload's type is `variant.type`, `void` for a variant without one, and any
      other is a compile error at the argument. An entry of `meta.variants` reads `.name`, `.type`, `.marks`, `.tags`,
      `.documentation` and `.span` as an entry of `meta.fields` does, R-072. A deserializer, R-177, and the subcommands
      of R-424 need it: both choose a variant by a name read at run time.
- [ ] **R-421** `meta.field_default(field)` returns `?F`, `F` the field's type: its declared default, `.none` for a
      field without one, the value a literal that leaves the field out holds. It is a constant, so `if let .some(value)
      := meta.field_default(field)` folds. Reading a config, R-177, and a command line, R-423, fill what the input
      leaves out by it.
- [ ] **R-422** `meta.tag_span(target, Tag)` returns `?meta.Span`, the span of the `Tag` on a field, a variant or a
      declaration, `.none` without one. `meta.tag_find` returns the tag's value, which has no span; a `@check` that
      rejects one of two tags reports at that tag, R-143, as R-178's duplicate environment variable does.
- [ ] **R-171** A library, `std/meta`, not the language: `meta.Field(T)` is `meta.enum_make` over `meta.fields(T)`,
      R-170, the enum of `T`'s field names, so `.votes` where a `meta.Field(Post)` is expected names the field `votes`
      of `Post` and a misspelt one is a compile error. Queries, validation rules, form bindings and sort keys name
      fields this way, never by string. That it needs nothing more is the acceptance test of R-170. `meta.Field` of a
      struct with no fields is an enum with no values, of size 0, `meta.values` of it is empty, and a `switch` over it
      needs no arm, as over `union {}`, R-060, so generic code over any struct never fails on a fieldless one.

### Libraries for services, data and interfaces

The libraries below prove the language expressive enough: each is plain nya over reflection, constructed types, tags
and compile time literals, with no compiler support. Text that reaches an interpreter is a distinct type, so injection
is a type error. Configuration a person writes is an `.nc` file, nya expressions evaluated against the struct they fill,
and data a program writes is an `.ns` file, one literal read in one pass; both are read by `std/serde`, at compile time
and at run time alike.

```nya
// A route is a function tagged with its method and path, checked against its parameters while compiling.
#http.Route.{ method = .get, path = "/todos/{id}", response = Todo, statuses = .{ .ok, .not_found } }
const todo_get := fn(exchange: *mut http.Exchange, id: TodoId) -> Result(http.Status, error.Error) {
    let .some(row) := todo_store().todos.find(exchange.memory, id)! else {
        return exchange.problem(.not_found, "no todo has that id");
    };
    let answered := row.as_todo();
    exchange.response.json(&answered)!;
    return .ok;
};

// Two routes on one method and path fail the build, and dispatch is a `switch` with a direct call per handler.
const ROUTES := meta.tagged_in(meta.module(), http.Route);
const TODOS_ROUTER := http.router("todos", ROUTES);
```

```nc
// assets/monsters.nc: a table a designer edits, so configuration; it has no scope line.
const monsters: Slice(*MonsterKind) = .{
    .{ id = "rat", name = "rat", glyph = 'r', faction = "vermin", damage = "1d3", health = 10 },
    .{ id = "goblin", name = "goblin", glyph = 'g', faction = "goblins", damage = "1d6+1", health = 16 },
};
```

```nc
// settings.nc: configuration a person writes. A `const` is a field and may name any other; a `let` is a helper.
const title := f"gnyame, {window.width} by {window.height}";
const window := .{ width = 1280, height = window_height };
const window_height: u32 = 720;
let unit := 8;
const margin := unit * 2;
const theme: Theme = .dark;
const text_contrast := if theme == .dark { 0.9 } else { 0.75 };
```

```ns
ns 1 2 096b6a9c12d76735
.{
    slot = "autumn",
    played_s = 5820.5,
    difficulty = .hard,
    position = .{ 12.0, 0.0, -3.25 },
    inventory = .{
        .{ item = "lantern", count = 1 },
        .{ item = "rope", count = 3 },
    },
}
```

- [ ] **R-172** Libraries, `std/html`, `std/sql`, `std/shell` and `std/url`, not the language: text that reaches an
      interpreter is a distinct type, R-044: `html.Safe`, `sql.Query`, `shell.Command` and `url.Url`. `html"..."` takes
      holes only, each escaped through the shape `html.Render`, which a type attaches to write itself as HTML, and
      `html.each(items, $render)` joins one rendering per item, and the language server serves the holes as nya. Only
      their module builds one, from a literal, R-195, from an escaping or quoting function, or from parameters bound
      separately. A `String` passed where one is expected is a type error, so injection is a compile error, not a review
      finding. `std/html` attaches `html.Render` to `String`, escaping its text, and to the scalar types, and
      `html.Safe` attaches it as the identity. `html.Safe`, `html.Attributes`, `html.Css` and `html.Script` are
      `html.Written` of one language each, with a literal each, `html"..."`, `attributes"..."`, `css"..."` and
      `script"..."`, and `html.each` joins renderings of any of them but a script, `$render` being a `fn(item: *T)` that
      returns the one it joins. `std/sql`'s literal checks only SQL syntax and binds its holes as parameters; checking
      it against models is `std/orm`'s addition, R-174, made only where `std/orm` is imported. That they need nothing
      more is the acceptance test of R-044 and R-195.
- [ ] **R-173** Templates are a library, not part of the language, and the language is expressive enough
      to write one in nya with no compiler support: `file.embed` reads the file at compile time, compile time code
      parses it and checks every hole against the struct it renders through `meta.Field`, R-171, reports an error at the
      hole's byte, R-195, and returns a constant whose rendering escapes each hole for where it stands, into the
      distinct types of R-172. `std/template` is that library; that it needs nothing more is the acceptance
      test of R-070, R-170, R-171, R-172 and R-195.
- [ ] **R-174** Database models are a library, not part of the language, and the language is expressive
      enough to write one: a plain struct is the model, compile time code derives its table, columns and migrations
      through reflection, R-072, and constructed types, R-170, names columns through `meta.Field`, R-171, and checks a
      `sql"..."` literal against the models with an SQL checker written in nya, binding its holes as parameters, R-195,
      R-172. A column read through an outer join is `?T`, and a relation readable only after a query loaded it is a type
      the library builds. `std/orm` is that library, over `std/db`, the connection to SQLite; that it needs nothing more
      is the acceptance test of R-070, R-170 to R-172 and R-195.
- [ ] **R-176** A library, the engine's `ui`, not the language: a user interface is written once as immediate mode
      calls, and a presenter, a compile time table, R-083, puts it on a GPU window, a terminal, or server rendered HTML.
      A program that picks a presenter per window at run time does so with a `switch` over the instantiations; there is
      no presenter value. A widget's id is its label and its `meta.caller()` location, R-063, so ids stay stable across
      frames and hot reloads without a hand written key. That it needs nothing more is the acceptance test of R-063 and
      R-083.
- [ ] **R-177** A library, `std/serde`, not the language: it reads and writes any type through reflection, R-072, R-225,
      in three formats: JSON on the web wire, `.ns`, R-408, for data programs write and read, and `.nc`, R-410, for
      configuration a person writes, which it only reads. `serde.json_parse(T, bytes, memory)`, `serde.ns_parse(T,
      bytes, memory)` and `serde.nc_parse(T, bytes, memory)` return `Result(T, serde.Error)`, and `serde.json_write(out:
      *mut text.Buffer, value, options: serde.JsonOptions = .{}, $secrets: serde.Secrets = .refused)` and
      `serde.ns_write`, R-408, return `Result(void, serde.Error)`, R-107, failing on a value they cannot write. The
      reader and the writer of a type are derived from it at compile time through `meta`, so no format builds a tree of
      dynamic values on the way. No tag leaves a field out of what is written, for now: a program that must not save one
      writes a struct without it. One set of field rules holds for all three: a struct is filled by field name, in any
      order, and a missing field, an unknown one and one given twice are errors, a field's default never standing in for
      a missing one unless `json_parse` is asked to, with `absent = .fill`, which also reads an option left out as
      `.none`, so a file always holds every value, as nyangine's configuration does; beside it only a file of an older
      version and one that lacks a key of a `Keyed`, both R-408, and an `.nc` file read over another or over defaults,
      R-410, R-412, may leave one out, and `serde.mend`, below, puts a default there and says so. An enum value and a
      union's variant are written by name, a set of `flags`, R-204, as its value names, a `distinct` as its base, its
      predicate, R-154, checked on reading, and a field whose type attaches `parse` and `format`, R-234, as a string.
      `std/text`'s `text.Fixed(n)`, a text of at most `n` bytes held where it is declared, is a string in every form,
      the plain one, R-431, among them, so a field may change between it and `String` without a migration; reading one
      of more than `n` bytes is `value_refused`, never a cut text, and one that is not UTF-8 fails as a `String` does.
      JSON writes a `u128` and an `s128` as a string of digits, since most peers keep a number in an `f64`, and reads
      one from either. A tuple is written as nya writes it, `(1, "a")`, and in JSON as an array. A map is an object in
      JSON, each key the text its value has there, a string's without its quotes, a key type that is no string, number,
      `char`, `b8`, enum or type with `parse` and `format` being a compile error, and in `.ns` and `.nc` a list of
      pairs, `.{ ("rope", 3) }`; it is written sorted by the text its key has in that format, in the binary form in
      `.ns` text, and a set by its element's, byte by byte and tags not looked at, so two writes of one value are equal,
      and is read in any order, a key or a set's element given twice being `syntax`, for an element at its set, whose
      path and first byte it has. A `Keyed(K, V)`, `std/keyed`'s table of one `V` for each value of the enum `K`, is
      written in every format but the plain form, R-431, as a struct with a field for each value of `K`, named as the
      value is, `.{ strength = 0.0, armor = 4.0 }`, since by position its values would go to other keys once the enum
      changes; R-408 says what a key left out reads as. A `?T` is its bare value or `.none`, in JSON `null`, and
      `.some(x)`, in JSON `{"some": x}`, only where that very value, written bare, would read as an absent one or as a
      `.some`, as the `.none` inside a `??T` or an enum's value named `none`; a reader takes `.some(x)` everywhere. A
      JSON string holding half a surrogate pair is `syntax` at its escape; `.{ surrogates = .replace }`,
      `serde.JsonOptions`, reads it as U+FFFD, and nothing is replaced unasked. `unknown_fields = .skip` there steps
      over a member the type has no field for, for a peer that may send more than the program knows, and `pretty = true`
      writes one member or element per line. A type holding a raw writing pointer, a function value or a handle is a
      compile error at the call naming the field, unless it attaches `Serializable` itself, R-237, by naming the type it
      is written as: `written_as: fn() -> type`, `written: fn(value: *Self) -> W` and `from_written: fn(written: W) ->
      ?Self`, `.none` being `value_refused`. An `@opaque` type but a set of `flags`, R-204, is read and written only
      through these three or its own `parse` and `format`, and without them it is a compile error, since a document
      would forge what its module alone makes, R-133. So is, unless it attaches one of these itself, a struct with a
      `b1` field that also has a `requires` clause or a `@niche`, and any union that has one, since nothing can ask the
      clause before the value stands: a program reads the type without it and makes the other from that. A `@c_union` is
      one too, as it does not say which variant it holds, and so are `container.Ring`, `container.Queue`,
      `container.Heap`, `container.Cache` and `handle.Pool`, whose fields say how they hold their values and not which:
      a program writes the values as a list. `serde.Raw` is any one JSON value kept as its text, for what a program
      passes on without knowing its shape: JSON holds it as it stands and `.ns` and `.nc` as a string, checked to be one
      value. Nesting past 128 levels, `serde.DEPTH_MAX`, is `limit_exceeded` in every format, inside a `serde.Raw` and a
      value stepped over too. `serde.Error` is a union of `missing_field`, `unknown_field`, `type_differs`,
      `unknown_name`, a name an `.nc` expression uses that nothing declares, `syntax`, a name given twice among it,
      `value_refused`, a value outside its type's range, one a predicate refuses or an expression that would trap, with
      the `meta.TrapKind`, `cycle`, `redacted`, `version_differs`, `corrupt`, `limit_exceeded` and `out_of_memory`; each
      carries a `serde.Failure`: `source`, the file's name, `offset`, `line` and `column`, the field's `name` and its
      `path` from the root, `inventory[1].count`, and `expected` and `found` as text, so printing one reads
      `settings.nc:3:20: window.width: expected u16, found 70000`. The bytes carry no name, so `ns_parse` takes a
      trailing `source: String = "", options: serde.NsOptions = .{}`, and `json_parse` and `nc_parse` one in their
      options, `serde.JsonOptions` and `serde.NcOptions(T)`. The place is the name for an unknown, repeated or undefined
      one, the stated type for a `type_differs`, or the value where none is stated, the operator or literal for a
      `value_refused`, the name that closes the circle for a `cycle`, the `}` that closes its struct, or the end of the
      file where none does, for a `missing_field`, and the first byte that cannot stand for a `syntax`; in a binary
      file, whose line and column are 0, it is the value's first byte. `found` shows a value tagged `#secret`, R-208,
      one inside it and one holding it as `<redacted>`, and an error inside a secret has the secret's own first byte,
      `name`, `path` and type, and beyond its variant of `serde.Error` tells nothing of what is wrong in it. Writing a
      type that holds one, in JSON or either form of `.ns`, is a compile error at the call unless it passes `.redact`
      for `secrets`, `serde.json_write(&mut out, value, .{}, .redact)`, for what is shown, or `.write`, for what is read
      back: a save that silently lost a password would be as bad as a leak, so neither is the default, and a type
      without a secret needs nothing. What prints, logs, dumps or lists a value passes `.redact` itself. What sends one
      makes no such choice for its caller: `std/http`'s responses and its `client.post` take the same `$secrets`,
      `.refused` by default, so a handler that returns a type with a secret does not compile until it says which it
      means. A type holds a secret where one is reached through its fields, elements, payloads, options, pointers,
      `distinct`s and what it is written as. A map whose key, or a set whose element, is or holds a secret is one secret
      as a whole, since its order and its keys would tell of it, and so is a value that holds one and is written as
      another type or through `format`, unless the type it is written as is or holds one itself, which then decides and
      so has to tag every secret it carries. Of a secret's value nothing shows, no name, key, count, variant or position
      inside it, though its declared type may. Redacted, it is `serde.REDACTED`, the string `"<redacted>"` in JSON and
      the bare word `<redacted>` in `.ns` text, and reading the string where a secret belongs, or the word anywhere but
      in a value stepped over, is `redacted`, an error that says the file was written without its secrets; `.write` of a
      secret whose own JSON is that very string is `value_refused`, so the two are never confused. Input never traps,
      whatever its bytes. A `!` on such a failure at compile time is an error at that offset of the file whose embedded
      bytes were read, R-143, no `source` needed, and since the compiler reads such a file only through `file.embed`,
      R-105, it has no reader of its own for one. `serde.mend(T, bytes, memory, source, defaults: ?*T = .none)` reads
      JSON and `.ns` text past what is wrong, for a file a person edits, where one bad line must not lose the others: it
      returns `Result(serde.Mended(T), serde.Error)`, the value and its `faults`, a `Slice(*serde.Fault)`, each a
      `serde.Error` and the text of the value used in its place, `<redacted>` for one that is or holds a secret, a part
      that does not read taking its default, from `defaults` or its struct, and an element that does not read being left
      out; what has no default breaks what it stands in, and a root that breaks, a newer format, the binary form and
      `redacted` stay errors, the last since the next save would lose the secret for good. A document of a newer version
      is read as far as the type goes and always has the fault `version_differs`, unless the version itself does not
      read, and the fault of a field the type does not have holds the field as it stands, `unread`, a `#secret`, so that
      a program can write it back. Past 1000 faults it is `limit_exceeded`, and the value used is cut to 64 bytes, as
      `found` and each name in a path are in every `serde.Failure`, so a report stays bounded. Where a document of a
      type that holds a secret is not well formed, nobody can tell where the secret ends, so its faults show nothing of
      the document. No other reader repairs anything, and the one other lenient read is of names: with `skipped`, a
      `?*mut list.DynamicArray(serde.Error)` in `serde.JsonOptions` and `serde.NsOptions`, a name its enum or union no
      longer has is stepped over, the element of a list, a set or a map it stands in being left out and a field taking
      the default it declares, and the error it would have been goes into the list, as does that of a field
      `unknown_fields` steps over. Where neither an element nor a field that declares a default is around it, an option
      that declares none being no such field, it stays an error, and so does each past the 1000th in the list, while a
      field past it is stepped over and counted in `skipped_more`, a `?*mut u64` of the same options, which without a
      `skipped` counts every field `unknown_fields` steps over. A field of a `Keyed` that names no value of `K` is
      `unknown_field`, and with `skipped` it is stepped over as such a field is, no `unknown_fields` needed, and goes
      into the list once for each type and name, however many tables hold it, and from a binary file whose schema names
      it in a type the read does not step over, even where no table does. That it needs nothing more is the acceptance
      test of R-072, R-170 and R-225.
- [ ] **R-408** A library, `std/serde`, not the language: an `.ns` file is nya serialization, one value of one type,
      written by a program and read back fast: a save, a level an editor writes, a cache, a recording, the build's
      output. It is read in one pass with no evaluation: no name refers to another, `400 * 2` is a `syntax` error, and
      the type says what comes next. It has two forms of the same value. The text form is for a file that is compared,
      merged or read by a person; the binary form, R-409, is for size and speed. Both have the extension `.ns`, and
      `serde.ns_parse` tells them by the first bytes, `ns ` for text and `0x89` for binary, which no UTF-8 text starts
      with; anything else is `syntax` at offset 0. `serde.ns_write(out: *mut text.Buffer, value, options:
      serde.NsOptions = .{}, $secrets: serde.Secrets = .refused)` writes text and `serde.ns_write_binary(out: *mut
      list.DynamicArray(u8), value, options: serde.NsOptions = .{}, $secrets: serde.Secrets = .refused)` binary, since a
      `text.Buffer` holds only text. The text form's first line is `ns <format> <version> <checksum>`: the format's own
      version, 1; the version of the data; and the XXH3-64 with seed 0 of every byte after that line, 16 lowercase
      hexadecimal digits, or `0` for none, which `.{ checksum = false }` writes and a person sets who edits the file by
      hand. The reader checks a checksum that is not `0` and fails with `corrupt`; where git turned the line ends into
      CRLF it hashes them as LF. A checksum finds damage, never an attacker. After the line stands one nya literal that
      `nya format`, R-004, leaves as it is, the bare word `<redacted>`, which is no literal, standing in it where a
      secret was left out, R-177, a struct's fields in declaration order: the root's fields or elements and a list's
      structs stand one per line, and any other value on one line while it fits, so two writes of one value are equal
      byte for byte; the reader tries the next declared field first and so rarely searches a name. The text states no
      types: every value takes its field's, a number that does not fit it being `value_refused`. An integer is written
      in decimal and a float as the shortest decimal that reads back to the same bits, positional with at least one
      digit after the point while its magnitude is 0 or from 1e-5 up to but not 1e16, `10.0`, and otherwise with one
      digit before the point, at least one after it and an exponent, `1.0e16`, `1.25e-7`; a NaN, always the canonical
      one, R-042, and an infinity as the field's type spells them, `f32.nan`, `-f32.infinity`; a string is written with
      R-106's escapes. `//` comments are read as in code and skipped, and no write keeps one, so a file with comments
      worth keeping is an `.nc` file. The data's version comes from the type's tag, `#serde.Document.{ version = 3,
      removed = .{ "mana" } }`, 0 without one. A field added in version 2 is tagged `#serde.Since.{ version = 2 }` and
      needs a default, an error at the tag otherwise, R-175: missing from a file of a lower version it takes that
      default, and from any other it is `missing_field`. A file has one version, its root type's: `Since` in a struct
      below the root counts in it, `removed` is read from each struct's own tag, and the `version` of a tag below the
      root is not used. A name in `removed` is skipped, and every other unknown name is `unknown_field`, unless
      `skipped` takes it, R-177. The one exception is a `Keyed`, R-177, since an enum gains and loses values without a
      version: a key that a file of any version leaves out takes `V`'s default and is `missing_field` where `V` has
      none. `V` has one where nobody has to guess it: `.none` for an option, 0 for a number, `false`, an empty `String`,
      `text.Fixed` or `Slice`, a `Keyed` whose own `V` has one, any other struct each of whose fields declares one, an
      empty set of `flags`, and an array, a tuple and a `distinct` without a predicate or a `@niche` whose parts have
      one; an enum, a union, a `char`, an `@opaque` type but `flags` and every other type have none, an enum's first
      value being nobody's choice. A key that `K` no longer has goes into `skipped` where that is given. JSON fills a
      key left out only with `absent = .fill`, and `.nc` only from what the file lies over, R-410. A file newer than its
      reader is `version_differs`. A change no such rule covers, a field renamed or of another meaning, is code:
      `serde.ns_version(bytes)` returns `Result(u32, serde.Error)`, and the program reads an old file as the old struct
      and converts it.
- [ ] **R-409** A library, `std/serde`, not the language: the binary form of `.ns` is a header of 24 bytes, a schema and
      the value. Every integer is little-endian and of the width written here. The header is the magic `89 6E 79 73`,
      `\x89nys`, a `u16` format version, 1, a `u16` of flags, bit 0 set where the type holds a secret and the call
      passed `.redact`, R-177, and any other bit `version_differs`, a `u32` data version, the schema's byte count as a
      `u32` and the XXH3-64 of everything after the header, 0 for none. The schema is a `u16` count of types and the
      types, each numbered from 0 where a walk of the root type, depth first and fields in order, first reaches it, so
      the root is 0 and a type used twice or inside itself is listed once and named by its `u16` number. A name is a
      `u16` byte count, at most 255, and its UTF-8, a longer name in the type being a compile error and in a file
      `corrupt`. A type is one kind byte, its high bit set where a value of it is one secret as a whole, by its tag,
      R-208, by that of the variant it is the payload of, or as R-177 says of a map, a set and a type written as
      another, and then: 0, a scalar, its name, `f32`; 1, a `String`, a `text.Fixed` and a type written through `parse`
      and `format`, nothing; 2, a `Slice`, a list and a set, the element's number; 3, an array and a vector, a `u32`
      count and the element's number, a map being kind 2 over a kind 5 of the key and the value, named `0` and `1`; 4, a
      `?T`, the number of `T`; 5, a struct, a `u16` count and each field's name, number and one byte, 1 where the field
      is tagged `#secret` and 0 otherwise, a tuple's fields being named `0`, `1` and so on; 6, an enum, the name of its
      integer type, a `u16` count and each value's name and value; 7, a union, a `u16` count and each variant's name and
      number, `0xFFFF` for one without a payload; 8, a set of `flags`, the number of its unsigned type and of its enum.
      A `distinct` is its base, a pointer its target, a `Keyed` the struct of its keys, R-177, and a type with its own
      `Serializable` the type it writes, and a type of more than 65,534 types is a compile error. Types are told apart
      as nya types after those reductions, a `text.Fixed` and a type written through `parse` and `format` being a
      `String` and a list and a set the `Slice` of their element, a map the `Slice` of its `(key, value)` tuple; the
      high bit keeps a type apart, and two structs, enums or unions are always two entries. So a file explains itself
      and no name is repeated per value. The value is its fields in schema order with no padding, no tags and no names:
      a scalar at its width, a `b8` and `b1` one byte of 0 or 1, a `char` a `u32`, an enum its value, a set of `flags`
      its bits, a union a `u16` variant index and the payload, a `?T` one byte and the payload, a `String`, a `Slice`, a
      list, a set and a map a `u32` count and the elements, the last two sorted as the text form sorts them, an array
      its elements; in a file with bit 0 set each value the schema marks secret, by its type's high bit or its field's
      byte, is the one byte 0, any other there being `corrupt`, its type still in the schema. The reader compares the
      schema with the one its own type would write, a constant: where they are equal it reads by code derived from the
      type, a `Slice` of a `Plain` type, R-331, that holds no `b1`, no `flags`, no predicated type, no `text.Fixed` and
      no other type written as another, its memory then being its encoding, in one copy, and where they differ it
      matches fields, enum values, variants and flags by name under R-408's version rules, the `#secret` bit and byte no
      part of the match and no difference, a field of another type being `type_differs`, since a file states its types
      here and a text one cannot. What was left out is for the file's own schema to say: reading such a value into any
      field is `redacted`, whether or not the reader's type has the tag, a skipped one is stepped over, and no type that
      holds a secret is read in one copy. Hostile input costs no more than its size: a count is checked against the
      bytes left before anything is allocated, a field, an element or a payload whose type encodes to no bytes, an empty
      struct or a `u32[0]`, is a compile error, a variant without a payload being none, and a file whose schema holds
      one is `corrupt` before its value is read, since it could ask for work without bytes, a `b8` that is not 0 or 1,
      an unknown variant, enum value or flag, unless `skipped` takes its name, R-177, text that is not UTF-8 and bytes
      after the end are errors, nesting past 128 levels is `limit_exceeded`, R-177, everything read is copied into
      `memory`, whose budget, R-188, ends in `out_of_memory`, and no read recurses past that depth. A value has one
      binary encoding, so reading a file with an equal schema and writing it again gives the same bytes but for the bits
      of a NaN, a checksum left out, bit 0 of a file that held no secret to leave out and a map or a set another writer
      left unsorted. A pointer is written as the value it points to, so shared data is written twice and cyclic data
      ends in `limit_exceeded`. A binary file is never opaque. `serde.ns_dump(out: *mut text.Buffer, bytes)`, returning
      `Result(void, serde.Error)`, needs no type: it writes the file as the text form, with the form, the versions, the
      sizes, the count of values and the schema as `//` lines under the first, and reads back as the same value. A file
      has a field's name once and its dump has it for every value, so a dump is at most 256 bytes for each byte of the
      file and 65,536 more, and has at most 16 places where a line may break, each part of a struct, a tuple, a list, an
      array or a set of `flags` and its two brackets, for each byte and 4,096 more, `limit_exceeded` past either. The
      sizes and the count leave the secret values out, since a size can tell a password's length.
      `serde.ns_difference(T, bytes, out)` compares the file's schema with `T`'s and returns `Result(u32, serde.Error)`,
      the number of differences, writing one line for each: the field's path, its type in the file and in `T`, and what
      a read does, `armor: absent in the file, u32 in the type, since 3: takes its default`, `mana: u32 in the file,
      removed: skipped`, `camera.zoom: f64 in the file, f32 in the type: refused`; of a `Keyed`'s key that is new it
      says that it takes its default, or that it is refused where `V` has none, and of one that is gone that it is
      refused without `skipped`. A `type_differs` from `ns_parse` names both types the same way. A value the schema
      marks secret, whatever it holds, is dumped as `<redacted>`, so reading a dump that holds one is `redacted`, R-177.
      `nya query data <file>`, R-340, prints the dump, and with `-type <symbol>` the differences. `benches/serde`
      measures, over a save of mixed records and a mesh of one `Plain` slice, bytes per second for reading and writing
      each form, with an equal and with a differing schema, `json_parse` and `json_write` over the same values, a plain
      copy of the bytes, and `nc_parse` over a theme of 200 fields. Its gates are orders, never figures nobody measured:
      binary reads faster than text and text faster than JSON; the absolute budgets are the first measurement's, at P8.
- [ ] **R-410** A library, `std/serde`, not the language: an `.nc` file is nya configuration, written by a person and
      read by a program: settings, themes, balance tables, a project's description. It is written in nya's own
      expression syntax, never a second language, and holds only what configuration needs. A file holds `const`
      declarations, each a field of the struct it fills, in any order, and no scope line, R-238. A declaration may leave
      its type out, `const window_width := 800;`, and the value then takes the field's type; a stated type, `const
      window_width: u32 = 800;`, must be the field's, `type_differs` otherwise, a type resolving by the name the
      reader's type gives it, so a file needs no imports. A file read as a type that is not a struct, a list of item
      kinds, holds one `const`. `let unit := 8;` names a helper value that is no field, visible below its line, of a
      name no other declaration or field has; a `.{ ... }` it holds has no type, so a path may go into it,
      `sizes.small`, but it is no field's whole value, `type_differs`; so a misspelt field is still `unknown_field`. An
      expression is a literal, a `.{ ... }`, a tuple `(a, b)`, an enum value or a union's variant; the name of a `const`
      or of a `let` above, followed by fields, `window.width`, an index into a list or its `count`; `+ - * / %`, the
      comparisons, prefix `-`, `and`, `or` and `not`, with nya's precedence and parentheses; an `f"..."` string whose
      holes are such expressions without format options; `if a { x } else { y }` as a value, its `else` required; a
      conversion `f32.(count)`; and a scalar type's constants, `u32.maximum`. A `const` may name any other, above or
      below, as in a scope, and one that reaches itself is `cycle`, naming the path. A field or a payload tagged
      `#secret`, R-208, itself, by its variant or by its type, takes only a literal or the whole value of another such
      field of its type, never a `let` or an operator, and nothing so tagged or holding it stands in an operator, a
      comparison, a hole or a `let`, nor is it the value of a field or an element that is not so tagged, a struct
      holding one being named whole only by a field of its own type, nor does a path go through one, to its field,
      element or `count`, `type_differs` otherwise, so no value built from a secret reaches a field that shows. There is
      no function, no call, no loop and no `switch`, so a file always ends and reads top to bottom as data, and code
      that computes a table stays in `.nl`, where it is checked, tested and debugged. An `.nc` file imports no other; a
      file laid over another, a user's theme over the program's, is read with `.{ base = &lower }`,
      `serde.NcOptions(T)`: a field it leaves out keeps the lower file's value, a name it does not declare reads that
      value, and a value the lower file computed is not computed again. It reaches no file, environment variable, clock
      or randomness, as compile time code has no effects, R-078, so one file and one type give one value everywhere; the
      environment and the command line are laid over the file by `std/config` and `std/cli`, R-178. No library writes an
      `.nc` file, since a write would replace the expressions and comments with their results: a program writes `.ns`,
      and a first configuration file is a copy of the shipped one, `file.write(path, file.embed("settings.nc"))`.
- [ ] **R-411** A library, `std/serde`, not the language: `serde.nc_parse` is the one evaluator of `.nc`, plain nya in
      `std`, so the program carries no compiler, and compile time code runs the same function over `file.embed`'s bytes
      in the interpreter; there is no second one in the compiler to drift from it. Its result is what the compiler gives
      for the same expressions in an `.nl` file: it applies the operators `std` attaches to each scalar type, so an
      overflow, a division by zero, an index out of bounds and a value outside its type, each a trap or a compile error
      in code, are `value_refused` at that operator or literal; `/` and `%` on signed operands are refused as R-116
      refuses them; operands of two types widen only where R-279 widens; untyped literals fold exactly, R-261, `1 / 3`
      being `0` in an `f32` field too. Where it cannot be exact it refuses and never differs: an untyped intermediate
      past 2,048 bits of numerator or denominator is `limit_exceeded`. Both branches of an `if` are checked and only the
      taken one is evaluated, and `and` and `or` skip their right side as in code. Each declaration is evaluated once
      and kept, so with no loop the work is bounded by the file; a value built out of itself again and again,
      `f"{a}{a}"` over forty lines, is bounded by the trailing options of `nc_parse`, `serde.NcOptions(T)`: `steps_max`,
      2^20 expression nodes, and `bytes_max`, 16 MiB of result, both by default, and nesting and a chain of references
      past 128 are `limit_exceeded`. The `nc_expression` fuzz target, COMPILER_SPEC, Fuzzing, holds the evaluator to the
      compiler: it generates a struct and an `.nc` file and compares `nc_parse` compiled, `nc_parse` interpreted and the
      same declarations, their types written out and each `let` a `const`, compiled as nya source, all three giving
      equal bits or all refusing, but for `limit_exceeded`, which only the first two may give; it never writes a `let`
      used above its line or a `#secret` tag, which R-410 refuses and code does not, nor a `let` of a bare `.{ ... }`,
      which code refuses, R-102, and `.nc` reads by path, and `std/serde`'s own tests hold those. A refused value's
      `found` is the value itself, so `unit * 40` in a `u8` field reads `expected u8, found 320`. `sites` in the
      options, a `?*mut list.DynamicArray(serde.Site)`, takes each field's path, line and column, which `std/config`
      keeps.
- [ ] **R-430** A library, `std/serde`, not the language: why a document does not read, how two values differ and what a
      type's documents look like are there to ask for, beside `ns_dump` and `ns_difference`, R-409. `serde.check(T,
      bytes, memory, source: String = "")` returns `Result(Slice(*serde.Error), arena.OutOfMemory)`, every error of a
      JSON or `.ns` document and not its first alone, an empty list saying that it reads: a value that fails is stepped
      over and the rest is read, up to an error past which nothing can be told, a `syntax`, `corrupt`,
      `version_differs`, `limit_exceeded` or `out_of_memory` one, and up to 1000 errors, `limit_exceeded` following as
      the last then. Of a binary document it gives the first alone, `ns_difference` telling the rest. `findings` in
      `serde.NcOptions(T)`, a `?*mut list.DynamicArray(serde.Error)`, takes the same list of an `.nc` file, and the call
      then fails with the first of them. `serde.differences(out: *mut text.Buffer, left: *$T, right: *T)` returns
      `Result(u32, serde.Error)`, the number of places at which two values differ, and writes a line for each,
      `window.width: 800, then 1280`: what a save changed, or what a round trip lost. A list is compared by position and
      a map or a set by its keys, an entry only one of them has showing as `absent` in the other; values are compared by
      their `.ns` text, so two NaNs are equal and `-0.0` and `0.0` are not. `serde.json_schema_write(T, out: *mut
      text.Buffer, options: serde.SchemaOptions = .{})` returns `Result(void, serde.Error)` and writes the JSON Schema,
      draft 2020-12, of what `json_write` writes and `json_parse` takes for `T`, for an editor or a peer in another
      language: each struct, union and enum once under `$defs`, the `///` lines of a type and a field as its
      `description`, an integer's range, a predicate that is a plain bound of the value or of a list's, a set's or a
      map's `count`, any other being the reader's alone to check, the bound of a `text.Fixed(n)` and of a `String`'s
      `count` in the `description`, since both count bytes and `maxLength` characters, and no field but the declared
      ones, each `required` unless `absent = .fill` lets it take its default or `.none`. `is_object = true` writes the
      root's own properties at the top, for a peer that follows no reference there, and `pretty` is on. A `#secret`
      value shows in none of these, R-177: it is one place in `differences`, which says that it differs and not how, and
      a field of the schema says `writeOnly`. A failed write leaves `out` as it was.
- [ ] **R-431** A library, `std/serde`, not the language: the plain form is a value in the fewest bytes, for a message
      between two runs of one build, a command, an event or a greeting, which make sure of that first, as it carries no
      name, no version and no schema; what a program keeps or another program reads is `.ns`. It goes through
      `wire.Writer` and `wire.Reader` of `std/wire`, which write integers and bytes into a slice the caller owns and
      read them back, a pure module that reaches no network and needs no grant, R-130. `serde.plain_write(out: *mut
      wire.Writer, item: *$T, $secrets: serde.PlainSecrets = .refused)` returns `Result(void, serde.PlainWriteError)`,
      `not_finite` for a NaN or an infinity, and `serde.plain_read(T, reader: *mut wire.Reader, into: *mut arena.Arena,
      $secrets: serde.PlainSecrets = .refused, memory_max: u64 = memory.MEBIBYTE)` returns `Result(T,
      serde.PlainReadError)`, `malformed`, `too_large` or `out_of_memory`, its texts and lists copied into `into` and
      taking at most `memory_max` bytes there besides what aligns them, since a short message can stand for a long
      value. One message may hold several values, so the caller asks two things once, at its end, which are no error of
      these two: `out.written()`, a `?Slice(*u8)`, is `.none` where not everything fit, and `reader.finish()` is `false`
      where bytes are left over. `serde.is_plain(T, secrets)` says which types have the form: numbers of at most 64
      bits, `b8`, `char`, `String`, `text.Fixed`, enums, `flags` and the structs, unions, tuples, arrays, vectors,
      `distinct`s and `Slice`s of them, and no pointer, container, handle, `b1`, type with a `@niche` but an index,
      `@c_union`, union with a `requires` clause, `Slice` of elements without bytes or `@opaque` type but `flags`,
      whatever that attaches; any other is a compile error at the call, and so is a type nested past 32 levels, which
      every recursive one is. So is a type with a value tagged `#secret` anywhere in it, unless the call passes `.sent`:
      a message goes out as it is, so there is no redacted form. Each value has one encoding and other bytes in its
      place are `malformed`, as is what the type itself refuses, a number out of range, an unknown enum value, a
      `requires` that does not hold, a text too long for its `text.Fixed` or one that is not UTF-8, so equal messages
      are equal bytes, and reading never traps. `serde.plain_copy(item, into)` copies a value with its texts and lists,
      and `serde.plain_bytes_max(T)` is the most bytes one takes, `.none` for a type with a `String` or a list.
- [ ] **R-412** A library, `std/config`, not the language: a running program reloads its `.nc` file in any build,
      `release` included. `config.Watched(T).open(path, .{ baked = file.embed("settings.nc") })` reads the file through
      `context.files`, the baked bytes where no file is there, and returns `Result(config.Watched(T), config.Error)`,
      the payloads of `config.Error` attaching `exit_code` 78, R-242. The program watches: `settings.poll()`, called
      where it calls `hot.safe_point()`, R-019, compares the file's stamp at most every 250 ms of `context.clock`,
      `interval` in the options, and when it changed reads and evaluates the file whole into a spare arena, one of
      three: the value shown, the one before it and the one being read. The stamp is taken before and after the read,
      and where the two differ the read is dropped and made again at the next poll; `open` makes it again at once, and
      after three such reads fails with `config.Error`'s `file_changing`. No thread, no callback and no kernel watch is
      involved, so a value changes only inside `poll` and never in the middle of a frame. `poll` returns `.unchanged`,
      `.changed`, or `.failed(failure)` with the `serde.Error`, whose `source` is the file's path, or the `file.Error`.
      A new value becomes visible all at once, `settings.value`, a `*T`, pointing to it once `poll` returned `.changed`;
      what the old one held stays readable until the next `.changed`, a failed read touching neither, and a thread that
      needs it longer copies it. A file that fails, or is gone, changes nothing: the last good value stays, and the
      failure is reported once per change of the file, not once per poll. What lies over the file is stated in the
      options, lowest first: `defaults`, a `?*T` under the file, whose fields the file may then leave out; `layers`,
      files laid over the first in order, R-410, each optional and followed the same way; `environment = "GNYAME"`, by
      which the variable `GNYAME_WINDOW__WIDTH` sets `window.width`, two underscores between the names of a path, and
      `GNYAME_WINDOW_WIDTH` a field `window_width`, two fields of one variable being a compile error; and `arguments`, a
      `Slice(*String)` of `window.width=800`, which a program takes from a repeated flag of its own, R-178. The last two
      set a field reached through structs, a list as a whole, hold `.nc` literals, a string as it stands, are read once
      at `open`, and lie over every reload; a name no field takes is a failure in them too. A program can always say why
      a setting is what it is. `settings.source("window.width")` returns `?config.Source` and `settings.sources()` walks
      one per leaf field: its `path`, its value as text and its `origin`, `.default`, `.file` or `.baked` with the file,
      line and column of the expression, `.environment` with the variable or `.argument` with its index, and
      `overridden`, the origins it lies over. `settings.changes()` is a `Slice(*config.Change)` of what the last
      `.changed` changed, each field's path, its text before and after and both origins, readable until the next, and
      `settings.revision` counts the values taken, the first being 1. `std/config` logs through `std/log`, R-265: one
      `info` record for the load and one for each reload, with the path, the revision, the time it took and each changed
      field's path, old and new value and origin, and one `warn` record for each refusal, with its `serde.Failure` and
      the revision that stays. A watched file is one of the program's live objects from `open` to `settings.destroy()`,
      its `#resource.Release`, R-318: it registers itself with `std/live`, the list of what a program holds open, R-432,
      as files and arenas do, under its path and the site of the `open` call, with its revision, its reloads, its
      refusals and when it was last read. The program walks that list, the console's commands show it, over the control
      socket too, R-432, R-353, and a crash report, R-208, prints it. A value tagged `#secret`, R-208, by its type, its
      field or its variant, or inside one, reads `<redacted>` in all of these, a refused argument's or variable's text
      included, a change of one says only that it changed, and its origin still shows. A half-written file fails, since
      every field is required and every declaration ends in `;`, and the next poll reads it whole; a layer, or a file
      over `defaults`, whose fields are optional, may show without its last ones for that one poll; a file whose stamp
      is younger than the interval when read is read again at the next poll, whatever its stamp then, equal bytes being
      `.unchanged`, so a second write inside the clock's resolution is not missed. `file.stamp(path)` is the call behind
      it, `Result(file.Stamp, file.Error)`, the size, the modification time and the file's identity, `Equatable`,
      crossing `context.files` as every file call does, R-224. So the simulation covers all of it: `std/config` tests a
      watched file over the simulated disk and clock with a writer that tears, delays, reorders and fails its writes by
      seed, and holds that `settings.value`, read from one file without `defaults`, always equals some version written
      whole where the disk stamps each write apart, and, with stamps as coarse as a real disk's too, that two intervals
      after the last fault it is the last one, and after every step each leaf's value equals the one its reported origin
      gives. A writer here truncates and writes, or renames, as editors do; one that overwrites a file in place without
      truncating it can show a mix of two versions until the next poll. A file read through `file.embed` alone is `nya
      watch`'s, R-018: the constant is evaluated again and patched, a failing one patching nothing.
- [ ] **R-178** A library, `std/cli`, not the language: a command line program declares its flags as a struct with tags,
      R-170, R-175, and `cli.parse(T)` reads `context.environment.arguments` and returns a `T`. A flag is written `-name
      value`; a boolean is set with `+name`, as Jai's `+Autorun`, and cleared with `-name false`, and `-name` alone on a
      `b8` is an error offering `+name`; `-/name value` comments a flag out: it is parsed and checked against the struct
      like any other, then ignored, so a disabled flag in a script stays valid. A field tagged `#cli.Positional` is
      taken by position, the path in `total numbers.txt`, and every other field is a flag. A repeated flag fills a
      `Slice(*T)` field, and a `#cli.Positional` slice takes every remaining argument. A field without a default is
      required, a usage error when absent. A value its field's type's `parse`, R-234, rejects, a word that is no number
      or one outside the type's range, is a usage error naming the flag. A value comes from the line, then the
      environment variable `#cli.Flag.{ environment }` names, `cli.Flag.environment: String` holding its name, then the
      field's default; configuration files stay in `std/config`, and `cli.given(&options, .field)` tells a set flag from
      a default. `#cli.Flatten` on a field puts the fields of its struct among the flags around it. One such field gives
      a program the flags a developer wants of any program, `#cli.Flatten diagnostics: cli.Diagnostics;`, and a program
      without it has none of them and may use their names itself. `cli.Diagnostics` holds four: `log: ?String = .none`,
      `-log debug` or `-log info,net=debug`, the levels of R-265 in the form `levels.set` takes, in place of what
      `NYA_LOG` set; `trace_file: ?String = .none`, `-trace_file run.perfetto-trace`, where the spans the build records,
      R-134, are written as a Perfetto trace at exit; `seed: ?random.Seed = .none`, `-seed 7`, 256 bits written as a
      number below 2^64 or as `0x` and 1 to 64 hexadecimal digits, the seed of `context.random` in place of a draw from
      `context.entropy`, R-224, the generator reseeded where it stands; and `replay: ?String = .none`, `-replay <file>`,
      which reruns a recording as `nya debug -replay` does, without the debugger: `cli.parse` does not return, the
      program starts again from its entry over the recording, with the recording's arguments and environment, and exits
      with its status. A recording of another build is refused, naming both build ids, R-165. `cli.parse` puts them into
      effect before it returns, and `cli.parse_from` only reads them, `options.diagnostics.apply()` doing the rest.
      Subcommands are a union of structs, dispatched by `switch`. A variant is chosen by its name as the first word,
      before its own flags, as `nya`'s commands are, R-001; a word naming no variant is a usage error. There are no
      abbreviations and no auto-correction, only suggestions, and duplicate or reserved names fail the build: a
      duplicate is two fields whose `#cli.Flag.{ environment }` name the same variable, an error at the second tag, or
      two flags of one name, which `#cli.Flatten` can bring together, an error at the field it tags, and the reserved
      names are `help` and `completions`, the parser's own flags, and `version` where R-425 gives a program one, an
      error at the field name, R-143. `-help`, from the fields' `///` lines, and `-completions <shell>`, its value of
      the enum `{ bash, zsh, nushell }` in the `-name value` form, print to standard output and exit 0, the latter that
      shell's one script, any other word being a usage error, exit 64; a usage error prints the closest flag and the
      usage line to standard error and exits 64 from inside `cli.parse`, which so takes no `!`, R-242, while
      `cli.parse_from(T, arguments)`, `arguments` a `Slice(*String)` as `context.environment.arguments` is, so
      `cli.parse(T)` is `cli.parse_from(T, context.environment.arguments)` exiting on its usage error, returns
      `Result(T, union { usage: cli.Usage; })`, `cli.Usage` the struct of R-426, which attaches `const
      cli.Usage.exit_code: u8 = 64;`, R-242. A program started with an argument that is not UTF-8 stops before `main`
      with exit 64. Parsing, help and completions are derived at compile time. That it needs nothing more is the
      acceptance test of R-170, R-175 and R-243. R-423 to R-429 extend it to the power of Rust's clap.
- [ ] **R-423** `std/cli` reads from a field's type what it can. Beside R-178's rules: a `?T` is optional and `.none`
      without a default; an enum takes its value names, lists them in help and completions, and explains them by their
      own `///` lines; a `T[N]` takes the next `N` words at each use, a positional one too, the words after its first
      whatever sign they start with, and fewer are a usage error; a distinct type's `requires`, R-240, or a type's own
      `parse`, R-234, validates; values that together break the `requires` of the struct they are read into are a usage
      error that names the entry, never a trap, and a union with a `requires` or a `@niche`, an `@opaque` struct and one
      with a `b1` field are refused while compiling; the first paragraph of `///` is the short help and all of it the
      full help. A repeated flag that is no slice keeps its last value. A tag says only the rest. `#cli.Flag.{ name,
      aliases, environment, value, plus, delimiter, hint, section, hidden }`: a name for a reserved word such as `type`,
      other names, R-178's variable, the value's name in help, what `+name` stands for on a flag that is no boolean, the
      `char` that splits one word into a slice's elements, the `cli.Hint` for completions (`automatic`, `nothing`,
      `files`, `directories`, `pattern: String`, `programs`, `users`, `hosts`), the heading in help, and whether help
      leaves it out. `#cli.Positional.{ verbatim = true }` takes every word from its place on, flags included;
      `#cli.Trailing` takes the words after `--`, which are positional without it. `#cli.Counted` on an integer adds one
      at each `+name`, `-name 3` setting it. `#cli.Flatten` puts a struct's fields among the flags around it, so
      programs share them; on a `?S` they are all or nothing, so one of them given makes those without a default
      required. `#cli.OneOf` on a union makes each variant a flag of which a line takes exactly one, at most one on a
      `?U`. A one-letter flag is a name or alias like any other, `-v`, never a second kind, and letters do not bundle.
- [ ] **R-424** Subcommands in `std/cli` nest: the variants of a union field without a tag are the commands, a `?U`
      making the command optional, and a command's struct may hold such a field again. A command also takes the flags of
      every struct above it, so `main add -verbose false` sets the program's `verbose`; a name or variable used twice
      along one path is therefore the compile error of R-178. `#cli.Command.{ name, aliases, section, hidden }` tags a
      variant. `#cli.External` on a variant of type `Slice(*String)` takes a command no other variant names and every
      word after it, for programs found at run time. A word is a positional or a command, never both: a struct with both
      is a compile error. A line without a required command prints the short help to standard error and exits 64.
- [ ] **R-425** `#cli.Program.{ name, version, author, after_help }` on the struct describes the program, and `-version`
      exists, and is then a reserved name, only where `version` is given. `-help` prints the full help and `-h` the
      short one unless the program has a flag `h`; both after a command describe that command. Help lists commands,
      arguments, flags and shared flags, or the tag's own sections, in declaration order, each with its values, default
      and variable, and colours by R-317's rule. It wraps no line, which the terminal does. `cli.help(T)`,
      `cli.manual(T)`, a manual page in roff for a build to install, and `cli.completions(T, shell)` return the texts.
      Completions offer nested commands, both forms of a boolean, enum values and each hint.
- [ ] **R-426** `cli.Usage` is `.{ kind, flag, argument, message }`: `kind` one of `unknown`, `missing`, `value`,
      `conflict` and `invalid`, and `argument` the index of the argument at fault, `.none` for one that is missing or
      came from the environment, so a test compares fields and no text. The message shows the line up to that argument
      with carets under it, then the closest name and the usage line. `--name`, `--name=value` and `-name=value` are
      unknown flags whose closest name is `-name`. `cli.invalid(&options, .field, message)` makes the usage error of a
      rule no type states, pointing at the word that gave the field, and `cli.exit(usage)` prints one and exits 64.
      `cli.parse_from` depends on its arguments and `context.environment` alone, so a line replays in a test.
- [ ] **R-427** Every parsed value knows its origin. `cli.parse` and `cli.parse_from` keep the origins of the last call
      for each struct type and the line of the last call in `context.cli`, a field `std/cli` adds to the context, R-200,
      so they are the calling thread's, and a test's own. `cli.source(&options, .field)` returns `cli.Source`, a union
      of `default`, `environment: String`, the variable, and `line: u64`, the argument's index; `cli.values(&options)`
      lists every field as `cli.Value.{ flag, written, source }`, which prints as `-scale 5 (environment SCALE)`;
      `cli.given` is a source other than `default`. `cli.command_line()` is the last parsed line as a shell reads it,
      with the variables it read in front. `cli.parse` writes it to the crash report, R-208, as the note `command line`,
      and to the log, R-265, at `debug`, as the program's first record. A value whose field or type is tagged `#secret`
      reads `<redacted>` in all of these, in help's defaults and in usage errors, where an unknown flag's `=value` and a
      word that follows a secret read so too, and a usage error leaves out every argument after the one at fault, which
      was not read yet.
- [ ] **R-428** `cli.Diagnostics`, the one field of R-178 that gives a program its development flags, in detail. `-help`
      lists them under the section `diagnostics`. The seed holds for the calling thread and for those it starts later,
      R-200, and a run without `-seed` draws a `random.Seed`, 256 bits, so that every run can be repeated; either goes
      to the log at `debug`, R-265, and into the crash report, R-208. A level that does not read, a `-trace_file` that
      does not open and a `-replay` that names no recording are usage errors.
- [ ] **R-429** `cli.form(T, name, documentation)` returns a `cli.Form`, a constant with the `parameters` of one
      command, for a program that reads commands from lines of its own, as `std/console` does. `form.read(T, words)`
      returns `Result(T, union { usage: cli.Usage; })` and never prints, exits, reads the environment or writes
      `context.cli`; `-help`, `-version` and `-completions` are unknown flags there unless `T` declares them. No word
      makes it trap, since a peer may have sent it. `form.usage()` and `form.help()` return the texts without the
      parser's own flags, and `form.shown(words)` the line for a log, `#secret` values as `<redacted>`, and where a form
      with secrets does not read, everything from the mistake on. `form.invalid(T, words, .field, message)` makes the
      usage error of a rule no type states, as `cli.invalid` does for `cli.parse`. A name used twice fails the build at
      the call, and so does, here and at `cli.parse`, a flag, command or program name of anything but ASCII letters,
      digits, `_`, `-` and `.`, since names stand in completion scripts. Reading takes time by the length of the line,
      for `cli.parse` too. What a form returns lives in `context.temporary`. Every text of `std/cli` that shows a word
      escapes its control characters.

# File kinds

| Extension | Holds                                                                                             | First line   |
| :-------- | :------------------------------------------------------------------------------------------------ | :----------- |
| `.nl`     | source: a scope's declarations and definitions                                                    | `scope name;` |
| `.ni`     | a foreign or binary library's declarations, written by `nya bind` or the build, R-086, R-256      | `scope name;` |
| `.nc`     | configuration a person writes: `const` declarations of nya expressions, R-410                     | none         |
| `.ns`     | serialization a program writes: one value, as text or as binary, R-408, R-409                     | `ns 1 <version> <checksum>`, or `0x89` in the binary form |

`build.nl` is an ordinary `.nl` file whose `main` takes a `*mut build.Builder`, R-008, and walks the build's messages,
R-260. Two other file names are special: `index.nl`, whose scope is its directory's, R-021, and `src/main.nl`, the root
of a directory without a `build.nl`, R-440. The special directory names are `vendor/`, `out/` and `internal`, R-228, and
at a project's root the name of a folder of the toolchain's `lib/` or of a binding is refused, R-021.

# Open questions

Undecided points that no current work waits for. The agent decides what current work waits for; `TODO.md`, Questions,
holds only a requirement of the designer's that cannot be met. Deciding one moves it into Decisions, in
`PROJECT_SPEC.md`, and into its requirement.

- Whether compile time allocation, `meta.arena()`, can fail. Options: never, running out being the memory budget's
  error of R-080; or as at run time, a `Result` compile time code handles.

- What `build.target` means inside a shader, where `std` tells the two runs apart with `meta.in_shader()`, R-095.
  Options: the CPU target's; or a GPU target of its own inside a shader, naming the stage and the format.
- The context table of `std/jit`, R-224. Options: one of its own, `context.jit`, simulated like the others; or folding
  it into `context.processes`.
- How `std`'s own non-platform modules such as `std/log`, `std/cli` and `std/hot` reach effects, R-265, R-178; the
  control socket of `std/log` and `std/hot` is settled, R-353. Options: they join R-130's platform modules; they write
  only through the tables of the platform modules they import; or each takes a grant of its own.
- The entity extension: a library over constructed types and tags, R-170, R-175, its form decided when the port
  reaches core's entity system. Options are open until then.
