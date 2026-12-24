# Fast, and kept fast

> **Ready.** The frontend and the checking of bodies are gated over a million lines from P2. Whole builds, the budget of
> each stage and memory follow with P4. This page is the plan of the chapter.

Speed is a requirement with a number, and a change that breaks the number does not land. Counting instructions gives the
same answer on a busy machine.

## What you build

You measure a stage, make it slower by a tenth and watch the gate refuse it.

## Sections

1. Measure one stage, on one thread.
2. Count instructions instead of time, and know what that hides.
3. Read a budget, and see who may raise it.
4. Keep the compiler small by counting its lines too.

## Rests on

- R-014, R-015, R-378
- `COMPILER_SPEC.md`, Benchmarks and budgets
- `COMPILER_SPEC.md`, Speed and memory budgets
- `COMPILER_SPEC.md`, Line budgets
- `PROJECT_SPEC.md`, Development
- `LANGUAGE_SPEC.md`, Compile speed
- `COMPILER_SPEC.md`, Parallelism
- `COMPILER_SPEC.md`, Tracing
