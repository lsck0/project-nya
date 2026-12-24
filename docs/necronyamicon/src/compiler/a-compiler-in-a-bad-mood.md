# A compiler in a bad mood

> **Ready.** The differential runs against the interpreter's reference mode come with P10. This page is the plan of the
> chapter.

The compiler is tested the way nya programs are. Its files, clock and threads are simulated, so a compile replays from a
seed, and faults are part of the plan.

## What you build

You run the compiler under a thousand schedules, let its disk fail, and replay the one run you pick from its seed.

## Sections

1. Swap the file system and the executor for simulated ones.
2. Get the same bytes from every schedule.
3. Generate programs that are valid, and compare every way to run them.
4. Fuzz a stage, and shrink what breaks it.
5. Plant a bug, and see how long it lives.

## Rests on

- R-321, R-346, R-378
- `COMPILER_SPEC.md`, Deterministic simulation with seeds and faults
- `COMPILER_SPEC.md`, Fuzzing
- `COMPILER_SPEC.md`, Live invariants
- `COMPILER_SPEC.md`, The crash funnel
- `LANGUAGE_SPEC.md`, What a passing run guarantees
- `COMPILER_SPEC.md`, Tracing
