# The build that listens

> **Waits for P5.** This page is the plan of the chapter.

A build program hears about every file, declaration and error while the compiler works, and it may answer. The workers
finish in any order, but the program always hears the same story in the same order.

## What you build

You write a `build.nl` that counts functions, run it under a hundred schedules, and get one list. Then you edit one body
and see how little of the loop runs again.

## Sections

1. Follow a message from the worker that made it to the loop that reads it.
2. Sort what finished early behind what is still missing.
3. Suspend the loop without stopping a worker.
4. Let an answer add a scope, and see which round it lands in.
5. Record what the loop read and did, and replay it up to the first change.

## Rests on

- R-080, R-243, R-245, R-246, R-260
- `COMPILER_SPEC.md`, The message loop (compiler side)
- `COMPILER_SPEC.md`, Canonical order
- `COMPILER_SPEC.md`, How it runs
- `COMPILER_SPEC.md`, Recording for reuse
- `LANGUAGE_SPEC.md`, The build's message loop
- `LANGUAGE_SPEC.md`, Evaluation
- `LANGUAGE_SPEC.md`, Constructed declarations
- `LANGUAGE_SPEC.md`, Checks, diagnostics and the build's message loop
