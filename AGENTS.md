# project-nya

The nya language and its toolchain, built from three specs, which are the whole truth of the project. This file is how
to work on it. "Go" means: read this file, then run the work loop until the designer stops you.

## Skills

The skills for working here are global, `~/.claude/skills/l-*`: `l-style` and its parts before writing anything,
`l-project-agents` at the start of work, `l-resources` before a heavy run. A rule they state binds here as if it stood
in this file; only an exception named here or in a spec lifts one. A workflow that took more than one obvious command to
work out becomes the skill `l-project-nya-<workflow>`, drafted here and sent to the `arch-dotfiles-*` session, which
places it. The `skills/nya/` of R-324, from P5, is a product and no skill for working here.

## The specs

- `docs/PROJECT_SPEC.md`: conventions, layout, the Plan with its phases, Development, and the Decisions log. Read it
  through Plan whole at the start of every session, a Decisions entry when a change touches what it decided.
- `docs/COMPILER_SPEC.md`: how the compiler is built, tested and measured. Read it whole before each phase.
- `docs/LANGUAGE_SPEC.md`: the language and the `nya` command. Read the requirements the current phase lists, and the
  section around each, before writing code for them.
- `docs/necronyamicon/`: the book, taught from the specs and never a rule; `src/writing-order.md` says how one writes
  it.

They take the place of a `specs/` directory. Ids `R-NNN` are one space across the three. A requirement is done, `- [x]`,
only when every test `tests/requirements.toml` lists for it passes. A rule the designer states goes into the spec it
belongs to, or into this file, in the change that first follows it, in their own words.

## Where the work stands

`docs/TODO.md`, and nowhere else: the state of the work, its order and each open item stand there, never only in an
agent's own memory or in a file under `.git/`. Raw findings and reviews may lie under `.git/findings-<date>/`, since
this repository is public; `docs/TODO.md` then has one entry for each, with its place and its count. Its header, which
`cargo xtask ci` reads, holds phase, week, start and timebox; at twice the timebox it needs `timebox_decision:
YYYY-MM-DD`. Read it first, update it before you stop.

- `## Now` and `## Last stop` are replaced, never appended to: git keeps the history.
- `## Next` holds the order of work, every open branch with its hash and what it still needs, and the open work.
- `## Questions` holds what only the designer can lift, a requirement that cannot be met. The change that answers one
  deletes it.

## The work loop

1. Take the next unticked item of the current phase, in the order Plan gives. A crash of the compiler is fixed before
   any other work.
2. Read its requirements and exit criteria. A phase's first item is its gate tests, PROJECT_SPEC, Development: all of
   them, with the public API they call and nothing behind it, in their own commit, named by R-id
   (`r123_overload_exact_tier_wins`), listed in `tests/requirements.toml`, hashed in `benches/budgets.toml`, and checked
   against the requirement text by a fresh reviewer before any implementation. Compiler features come before tests: no
   gate test is written ahead of the current phase.
3. Implement: public API, then bodies.
4. Verify: `cargo xtask ci fast`; `cargo xtask ci full` once a feature is finished. A run is passed only when it ran and
   passed; say "not run" otherwise.
5. A fresh reviewer agent answers `PASS` or `FAIL`, each finding a `file:line` and the rule it breaks. Its brief is the
   diff, the R-ids with their text, this file and `l-persona-reviewer`, never the author's reasoning. Fix every FAIL.
6. Commit on the trunk, tick the requirements, update `TODO.md`. When a phase's exit criteria all pass, report it there
   and start the next.

"If I state a goal, I state a goal. Everything else is a hard requirement." Code that breaks one does not land, and one
that no test holds yet is reported to the designer at once.

No decision is made in code alone: it stands in a spec first. Where a spec is silent, unclear or contradicted by a
measurement:

- A fix that follows from the specs' principles and drops or contradicts no requirement goes into the spec in the same
  change, with a dated Decisions entry, "decided by the agent, under the principles of ...".
- What is open is yours to decide, never a reason to wait: "Move forward mostly independently [...] do best effort um,
  decisions for now. Unless I actually change that requirement or I actually give feedback myself."
- A requirement the designer stated still stands, and the budgets, the phase order and the public syntax the designer
  set are such requirements. One that cannot be met goes under `## Questions` with the evidence and a recommendation,
  and work goes on with everything that does not depend on it.

## Every stage, from the first commit

R-378 lists what a stage has before it is done: data layout, memory, threads, benchmark and budget, tests, fuzz target,
traces and logs, a dump, and its `[stage.<name>]` row in `benches/budgets.toml`. `cargo xtask ci` checks the list. Two
clauses a reviewer checks by hand, and answers FAIL with the measured count:

- "If I say zero allocations, data oriented programming, maybe follow that." Flat arrays indexed by `u32` ids, memory
  reserved up front, no `Vec`, `Box`, `String` or `Arc` per node, function, name or type. A stage's allocator calls do
  not grow with its input.
- Work runs in batches over a file's arrays, on all threads, laid out for the 64 byte cache line. No serial loop over
  independent items.

"We focus on extreme inspectability, traceability, and logging, as well as simulation testing. It's literally the entire
point of why we're doing this." No port, refactor or simplification drops introspection.

## Commands

- Every project command is `cargo xtask <command>`, `cargo xtask commands` lists them, and a new one is added there,
  never as a script. PROJECT_SPEC, Development, says what each step of the gate runs.
- `cargo xtask ci fast` before every commit; `cargo xtask ci full` at a finished feature, every few hours of work and,
  with `gate: <phase>` in `TODO.md`'s header, at a phase's exit. A failure is one line starting `ci: FAIL`.
- Week 1's command: `cargo test --no-fail-fast --test determinism --test checklist -- --skip hello`. A later week's is
  added once it passes `cargo xtask ci full`. A test listed for a phase after P0 may fail in it.
- A failing seed replays from the line that reports it: `NYA_SEED=<n> cargo test --test <t> <name>`, `cargo run
  --package cli --features simulation --bin nya-sim -- -replay <n>`, `-compiler_seed <n>` on `$NYA_BIN`, or `cargo xtask
  fuzz <target> <input>`. Fix it with that seed or input as a test.
- Heavy builds and tests run through `fence <cmd>`; `cargo xtask ci` and `cargo xtask fuzz` enter it themselves. Agents
  in any number, at most 75% of the CPU, and few gates at once: above a load of 70 a gate took 93 minutes in place of
  35.

## Conventions

- Layout: PROJECT_SPEC, File system structure, is the map. A new file needs its row there in the same commit.
- Done properly from day one: no stub that fakes a result, no special case where the spec names a mechanism, no disabled
  test, no budget raised to pass. What a phase cannot do yet is unreachable or a reported error. A temporary the Plan
  orders is a row of PROJECT_SPEC's temporaries table, marked `// temporary(<name>): until P<n>`; `cargo xtask ci` fails
  any other marker, `TODO`, `FIXME`, `XXX` or `HACK`. The five honesty rules of Development hold for every change.
- Readable Rust code, the first rule weighing most:
  - The pipeline is visible. A stage's module header is a short numbered list from what goes in to what comes out,
    naming the function of each step; the entry function reads as those steps, and the functions stand in that order. A
    step hidden as a side effect of another becomes a step of its own. Headers are short plain sentences; a dense rule
    stands at the function that keeps it.
  - Names say what happens to what, subject first, then the verb. Too vague are `enter`, `leave`, `pass`, `node`,
    `step`, `chain`, `form`, `mark`, `settle`, `rest`, `truth`, `dispatch`, `of`, `at`, `first`, and `Body` without
    saying whose.
  - Structs with named fields instead of tuples, no `.0` and `.1`, no `match` over a tuple of options or booleans. One
    thing decided at a time, with early returns and `let else`. One step per line, and a lookup carries its own error.
  - A big `match` is fine where each arm is short and clear. No function is split for its count of lines alone.
  - `cargo xtask style` counts what still breaks the skills' code rules in `benches/style.toml`, whose rows only fall.
- nya code: `let a := Type.{ ... }`, never `let a: Type = .{ ... }`; `defer call();`, a block only for two statements or
  more; failures passed on with `!` and `?`, never by a block that only returns the failure.
- Dependencies and tools at the exact versions of COMPILER_SPEC, Dependencies. A new one, or a new version, is a spec
  change.
- Determinism: time, files, threads and randomness go through the harness traits. `.clippy.toml` holds the disallowed
  lists, and an exemption stands only in COMPILER_SPEC, Deterministic simulation with seeds and faults.
- A fix starts with a failing test. Budgets in `benches/budgets.toml` never rise without a dated decision.
- Merge policy: agent. Trunk based: each change lands on `master` once review, tests and `cargo xtask ci fast` pass, in
  small steps, and is pushed to `origin`, where `master` is to be the only branch. No tags, no versions.
- Commits: one line, `type(scope): summary`, imperative, lowercase, no body, the types those of `l-style-tooling`.
- `README.md` is written by the designer only: never edit, stage or land a change to it.
- This repository is public. A bug a port finds in the C nyangine is never written into it.
- The interpreter and the lowering are written by separate agents, each briefed with the requirement ids, their text and
  the opcode table, never the other's code.
- Reports to the designer are one to three lines: what changed and what needs their decision.

## Machine

Every package comes from the project's devenv: `devenv shell -- <cmd>` runs one command in it, and `cargo xtask ci`
enters it by itself. Take no tool from the machine or the dotfiles but `fence`: no rustup, no `rust-toolchain.toml`. A
new tool is a change to `devenv.nix`. LLVM, clang and lld are read from `LLVM_SYS_231_PREFIX`, never from `PATH`. Build
output goes to `target/` and `out/`; delete what a task made when it ends. Every worktree shares one compiler cache for
Rust dependencies: `devenv shell -- compiler-cache --show-stats` prints its hits.

The main checkout, `~/projects/project-nya`, is what the whole system uses, by symlink and never by a copy: "the last
release build and the master lib/plugin is what everything on the system gets". `nya` on `PATH` is its
`target/release/nya`, which reads its `lib/`, and Neovim loads its `editors/nvim`. So it stays on `master`, work happens
in worktrees, and its release build is never deleted. Rebuilding it is a manual step.

## Gotchas

- The specs cite the design repository, where they were written: "design repo: ..." paths, `experiments/`, the glyphs
  prototype, and `examples/overview.nl` until the designer brings it before P6. They are provenance, never look for
  them.
- An xtask that does not build ends with cargo's own error and no `ci: FAIL` line.
