# Change one thing

> **Ready.** This page is the plan of the chapter.

The specs say what the compiler has to do, and a test names the requirement it checks. With these two you can change a
stage without knowing all the others.

## What you build

You take a small requirement that is still open, write its test, make it pass and get it through the gate.

## Sections

1. Find the requirement, and the stage that owns it.
2. Write the test first, and see it fail.
3. Add what a stage needs besides code, its benchmark, its dump and its fuzz target.
4. Run `cargo xtask ci fast`, and read what it says.
5. Decide what the spec left open, and write that down.

## Rests on

- R-145, R-378
- `PROJECT_SPEC.md`, Development
- `PROJECT_SPEC.md`, The toolchain repository
- `COMPILER_SPEC.md`, The test suite
- `LANGUAGE_SPEC.md`, Every error once, where the reader wrote it
- `COMPILER_SPEC.md`, Tracing
