# project-nya

The nya language and its toolchain, built from three specs. They are the whole truth of the project; this file is how
to work on it. "Go" means: read this file, then run the work loop below until the designer stops you.

## Skills

The skills for working here are global, `~/.claude/skills/l-*`, and every harness lists them. Load `l-style` and its
parts before writing anything, `l-project-agents` at the start of work, `l-resources` before a heavy run. A workflow of
this repository that took more than one obvious command to work out becomes a skill `l-project-nya-<workflow>`: draft it
and send it to the `arch-dotfiles-*` session, which places it. This repository has no skills directory for its own
work; `skills/nya/` is a product, the skill for writing nya that R-324 ships.

A rule a skill states and this file does not is as binding as one written here. Where the two differ, this file and the
specs win only if they name the exception; otherwise report it under `## Questions`.

## The specs

- `docs/PROJECT_SPEC.md`: conventions, layout, the Plan (phases P0 to P13, their requirements and exit criteria, the
  first four weeks, Development) and the Decisions log. Read it through Plan whole at the start of every session; read
  a Decisions entry when a change touches what it decided.
- `docs/COMPILER_SPEC.md`: how the compiler is built: pipeline, data layout, queries, code generation, budgets,
  dependency pins, how the compiler itself is simulated, fuzzed, traced and benchmarked. Read it whole before the first
  code and before each phase.
- `docs/LANGUAGE_SPEC.md`: the language and the `nya` command. Read the requirements the current phase lists, and the
  section each one sits in, before writing code for them.
- `docs/necronyamicon/`: the book of nya, taught from the specs and never a rule; its `src/writing-order.md` says which
  chapter a landed phase brings and how one is written.

Ids `R-NNN` are one space across the three. A requirement is done, `- [x]`, only when every test
`tests/requirements.toml` lists for it passes.

## Where the work stands

`docs/TODO.md` holds the current phase, its start date and timebox, the open spec gaps and questions for the
designer, and the stopping point of the last session. Read it first; update it before you stop. If it does not exist,
the project is at its start: create it with the header below, P0's timebox being 28 days from the first commit, then
`## Now`, `## Next`, `## Spec gaps decided by the agent`, `## Questions` and `## Last stop`. `cargo xtask ci` reads the
header.

```
phase: P0
week: 1 of First four weeks
started: YYYY-MM-DD
timebox_days: 28
designer_days: 0
```

At twice the timebox the designer's dated decision that cuts, splits or extends the phase adds `timebox_decision:
YYYY-MM-DD` to the header, and `cargo xtask ci` fails until it does.

Where the work stands, open branches, approvals and pending decisions stand in `TODO.md` alone, never in an agent's own
memory or in a file under `.git/`. A rule the designer states goes word for word into the spec it belongs to or into this
file, in the same change.

The report to the designer is `TODO.md`: the phase's state under `## Now`, what needs them under `## Questions`, and
what the session did under `## Last stop`.

## The work loop

1. Take the next unticked item of the current phase, in the order Plan gives: First four weeks, then the Phases table.
2. Read its requirements and exit criteria. At a phase's first item, write all its gate tests first, with the public
   API they call and nothing behind it, in their own commit, open until the phase passes, PROJECT_SPEC, Development;
   named by R-id (`r123_overload_exact_tier_wins`), listed with their phase in `tests/requirements.toml`, each test
   hashed in `benches/budgets.toml`. A fresh reviewer agent checks them against the requirement text before any
   implementation. In week 1 the skeleton commit comes before P0's gate commit.
3. Implement: public API, then bodies. Data-oriented as COMPILER_SPEC lays it out; parallel from the phase a stage
   lands (R-015); every budget in `benches/budgets.toml` holds.
4. Verify: the phase's command and `cargo xtask ci fast`; `cargo xtask ci full` once a feature is finished. A run is
   passed only when it ran and passed; say "not run" otherwise.
5. A fresh reviewer agent reviews the change against the R-ids' text and this file. Fix every FAIL.
6. Commit on the trunk, tick the requirements, update `TODO.md`. When the phase's exit criteria all pass, report the
   phase to the designer in `TODO.md` and start the next.

A reviewer's brief is the diff, the R-ids it serves with their text, and this file, nothing else; it answers `PASS`
or `FAIL`, each finding a `file:line` and the rule it breaks.

What the designer calls a goal is a goal. Everything else they state is a hard requirement: code that breaks one does
not land, and one that no test holds yet is reported to them at once, never left among the open tests in silence.

Implementation makes no decisions. Where a spec is silent, unclear or contradicted by a measurement, that is a spec
gap:

- If the fix follows from the specs' stated principles and drops or contradicts no requirement, write the requirement
  text, add a dated Decisions entry ("decided by the agent, under the principles of ..."), update Plan if work moves,
  all in the change that needs it, then go on.
- If it would drop, reverse or contradict a requirement, or change a budget, a phase order or a public syntax, write
  it under `## Questions` in `TODO.md` with the options and a recommendation, work on something else meanwhile, and
  never guess.

When only questions block the current phase and the designer is absent, take the next item that no question blocks:
the next phase's independent work, a test tier, a budget measurement. When nothing is left that no question blocks,
write `## Last stop` and stop.

## Every stage, from the first commit

A stage, crate or pass is not done, and `cargo xtask ci` fails it, until it has all of these, R-378:

- Data-oriented layout: flat arrays indexed by `u32` ids, no per-node boxes, element sizes fixed by const asserts.
- No allocation per item: memory is reserved up front in arenas, and a stage's allocator calls do not grow with its
  input. No `Vec`, `Box`, `String` or `Arc` made per node, function, name or type. Work runs in batches over a file's
  arrays, on all threads, laid out for the 64 byte cache line. A reviewer answers FAIL to a change that adds a per-item
  allocation or a serial loop over bodies, and names the count or the cycles per line it measured.
- A `divan` benchmark in `benches/<name>.rs` and a `gungraun` instruction-count gate in `benches/<name>_ir.rs`, run at
  one thread, with its budget in `benches/budgets.toml`.
- Unit, property and simulation tests, a simulation test running the stage over the simulated `FileSystem` and
  `SimulatedExecutor` under seeded schedules and faults, and a fuzz target.
- Trace spans at its entry points through the harness probe macro; leveled, structured logging through the harness
  logger only (never `println!`); counters for items, cache hits, bytes and arena peak in the trace.
- A dump of its data through `-compiler_dump <stage>` from week 1, and through `nya query` from P2.

A stage is a `[stage.<name>]` row of `benches/budgets.toml` naming each of these; the harness, the driver and the
generator are rows marked `infrastructure = true`, naming sources, a bench and tests. Every source file under `crates/`
belongs to at least one row, `syntax.rs` to `lex` and `parse`, or the checklist fails; a crate root of only `//!` and
module lines is excepted, and once the checklist lands a crate holds code only with its first row. Each fuzz target is a
function in `crates/fuzz/src/targets.rs` that `cargo test` runs on stable; `fuzz/fuzz_targets/` wraps it once it
has a body.

## Layout

PROJECT_SPEC, File system structure, is the map: a new file needs its row there in the same commit.

## Commands

Each week's command is listed here; week 1's from the start, each later one added once it passes `cargo xtask ci full`.
A week passes once every unlisted test and every P0 test its command runs passes, PROJECT_SPEC, First four weeks: a
failing test that `tests/requirements.toml` lists for a phase after P0 is left out, so `cargo test` exits non-zero on
those while the week passes.

- Every project command is `cargo xtask <command>`: `cargo xtask commands` lists them, and a new one is added there,
  never as a script. Heavy builds and tests: `fence <cmd>` (memory, CPU and IO caps); `cargo xtask ci` and `cargo xtask
  fuzz` enter it themselves.
- The gate has two modes: `cargo xtask ci fast` before every commit, everything but the simulation and fuzz tiers on the
  development build; `cargo xtask ci full` at a finished feature, every few hours of work and at each gate, a release
  build with the simulation, fuzz and bench tiers against it; at a phase's exit gate write `gate: <phase>` into
  `TODO.md`'s header, which makes that `cargo xtask ci full` the gate's run, a hundred times the seed budgets, ten times
  the input budgets and an hour of fuzzing. `cargo xtask ci` alone prints its usage and exits 2; PROJECT_SPEC,
  Development, says what each runs and which targets are the full tier. Every failure is one line starting `ci: FAIL`,
  but an xtask that does not build ends with cargo's own error.
- Week 1: `cargo test --no-fail-fast --test determinism --test checklist -- --skip hello`, the planted 10% instruction
  regression among them; the hello tests are week 4's.
- A failing seed replays from the line `cargo xtask ci` printed: `NYA_SEED=<n> cargo test --test <t> <name>`, `cargo run
  --package cli --features simulation --bin nya-sim -- -replay <n>` for a simulation, or `-compiler_seed <n>` on
  `$NYA_BIN`, which `cargo xtask ci fast` builds in debug and `cargo xtask ci full` in release; fix it with that seed as
  a test. A `fuzz-smoke` finding replays from the `cargo xtask fuzz <target> <input>` its line prints; fix it with that
  input as a test. A finding that needs the inputs before it replays from the directory of them its line prints, given
  in the input's place. The same command without the input fuzzes one target by hand.

## Conventions

- Done properly from day one, no quick hacks: no stub that fakes a result, no `todo!()` or `unwrap()` standing in for
  error handling, no special case where the spec names a mechanism, no "fix later" comment, no disabled test, no budget
  raised to pass. What a phase cannot do yet is unreachable or a reported error, never a shortcut. A shortcut found in
  review is a FAIL. A temporary the Plan orders is a row of PROJECT_SPEC's temporaries table, marked `//
  temporary(<name>): until P<n>` in code, and `cargo xtask ci` fails any other marker, `TODO`, `FIXME`, `XXX` or `HACK`.
- Readable Rust code, the first rule weighing most:
  - The pipeline is visible. A stage's module header starts with a short numbered list from what goes in to what comes
    out, naming the function of each step in the order they run; the entry function reads as those steps, one named call
    each, and the functions stand in the file in that order. A step hidden as a side effect of another becomes a step of
    its own. Headers are short plain sentences; a dense rule stands at the function that keeps it.
  - Names say what happens to what, subject first, then the verb, so that a reader who sees only the call knows what it
    does. Too vague are `enter`, `leave`, `pass`, `node`, `step`, `chain`, `form`, `mark`, `settle`, `rest`, `truth`,
    `dispatch`, `of`, `at`, `first`, and `Body` without saying whose. One word for one thing across the crates.
  - Little destructuring: structs with named fields instead of tuples, no `.0` and `.1`, no `match` over a tuple of
    options or booleans. Decide one thing at a time, with early returns and `let else`.
  - One step per line, and a lookup carries its own error.
  - A big `match` is fine where each arm is short and clear. Do not split a function for its count of lines, and add no
    layer that only hides a call.
- Reviewer: a fresh agent for each change, briefed as The work loop says.
- Merge policy: agent. Trunk based: each change lands on `master` once review, tests and `cargo xtask ci fast` pass, in
  small steps. The trunk, `master`, is pushed to its remote `origin` once each change lands. No tags, no versions.
- Commits: one line, `type(scope): summary`, imperative, lowercase, no body. No AI attribution, anywhere.
- Rust and its toolchain pinned in `devenv.nix`, the edition in `Cargo.toml`, the nixpkgs, rust-overlay and devenv
  revisions in `devenv.yaml` and `devenv.lock`; dependency and tool versions exactly as COMPILER_SPEC, Dependencies,
  pins them. A new dependency or a version change is a spec change.
- Determinism: time, files, threads and randomness go through the harness traits, so every run replays from its seed.
  `.clippy.toml` holds the disallowed lists; the exempt files and how each is exempt are COMPILER_SPEC, Deterministic
  simulation with seeds and faults, and an exemption is added only there.
- Tests: deterministic simulation with fault injection, fuzzing, property and golden tests, as COMPILER_SPEC's testing
  sections say. A fix starts with a failing test.
- Performance is a requirement: budgets in `benches/budgets.toml` never rise without a dated decision. Each `cargo xtask
  ci full` gates on instruction counts and runs the wall-time clauses on the reference machine, at each finished feature
  and each gate, PROJECT_SPEC, Development.
- The five honesty rules of PROJECT_SPEC, Development, hold for every change, and `cargo xtask ci` checks them.
- Parallel work: agents unbounded, each heavy build or test through `fence`. The interpreter and the lowering are written by separate
  agents, each briefed with the requirement ids, their text and the opcode table, never the other's code.

## Machine

Every package the project needs comes from its devenv: `devenv shell` enters it, `devenv shell -- <cmd>` runs one
command in it, and `cargo xtask ci` runs inside it: from any other shell it runs itself again through `fence devenv
shell`, so `cargo xtask ci fast` works from any shell that has cargo, clang and mold, and `devenv shell -- cargo xtask
ci fast` from any other. The devenv holds packages and environment, no script. Install nothing system-wide, change no
system config, and take no tool from the machine or the dotfiles: no rustup, no `rust-toolchain.toml`; a new tool or
version is a change to `devenv.nix` and COMPILER_SPEC, Dependencies. The devenv's LLVM, clang and lld 23.1.7 carry every
component also as a static archive; the build reads `llvm-config` from `LLVM_SYS_231_PREFIX`, which the devenv exports,
never from `PATH`, and stops with a clear error on any other version. Build output goes to `target/` and `out/`, the
devenv's state to `.devenv/`; delete what a task made when it ends. Every worktree shares one compiler cache on the
local disk, for Rust dependencies: `devenv shell -- compiler-cache --show-stats` prints its hits.

## Gotchas

- The specs cite the design repository, where they were written: "design repo: ..." paths, `notes/`, `experiments/`, the
  glyphs prototype, and `examples/overview.nl` until the designer brings it before P6. They are provenance, not files of
  this repository; never look for them. Every number and rule a decision rests on is stated in the specs.
- `tests/examples.rs` arrives as the prototype's golden tests, a reference only; week 4 rewrites it.
