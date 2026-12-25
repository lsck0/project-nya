# Errors are values

> **Ready.** `Option`, `Result`, `?`, `!` and `defer` run today. This page is the plan of the chapter.

An operation that can fail returns the failure. There are no exceptions, so what can go wrong stands in the signature,
and passing it on costs one character.

## What you build

The familiar learns to eat from a named bowl. The bowl may be missing, empty or full of something no cat eats, and each
of these comes back as a value that `main` turns into a line of text.

## Sections

1. Return `?T` where something may be absent, and unpack it with `let` and `else`.
2. List the failures of a function in a union, and return them through `Result`.
3. Pass a failure on with `!`, and read in `language/core` what `!` does.
4. Clean up with `defer`, on every exit or only on the failing one.
5. Tell a failure from a bug. A bug traps, prints its place and ends the program.

## Rests on

- R-034, R-035, R-036, R-056, R-064, R-121, R-253
- `LANGUAGE_SPEC.md`, Option, Result and early return
- `LANGUAGE_SPEC.md`, Cleanup and resources
- `LANGUAGE_SPEC.md`, Assertions and traps
- `LANGUAGE_SPEC.md`, Declaration and return
