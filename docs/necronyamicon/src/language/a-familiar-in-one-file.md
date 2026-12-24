# A familiar in one file

> **Ready.** `nya run`, `nya check`, `nya build` and `nya format` work on a program like this today. This page is the
> plan of the chapter.

A nya program is a file, and one command runs it. There is no project to set up and nothing to configure before the
first line prints.

## What you build

You summon the familiar. It is a cat with a name and a hunger, and it says one line when it wakes. You run it, format
it, build it into an executable and send that file to a friend.

## Sections

1. Write `familiar.nl` with its scope line, one import and `main`.
2. Run it with `nya run` and find the executable that `nya build` left in `out/`.
3. Bind names with `const` and `let`, and see what `mut` allows.
4. Attach a first function to the cat and call it with a dot.
5. Make a mistake on purpose and read the error it gives.

## Rests on

- R-001, R-002, R-004, R-008, R-026, R-027, R-185, R-210, R-238, R-258
- `LANGUAGE_SPEC.md`, Scopes and files
- `LANGUAGE_SPEC.md`, Imports and the prelude
- `LANGUAGE_SPEC.md`, One executable
- `LANGUAGE_SPEC.md`, Programs and build.nl
- `LANGUAGE_SPEC.md`, Declarations and blocks
- `LANGUAGE_SPEC.md`, Attached functions
- `LANGUAGE_SPEC.md`, Constants, locals and header blocks
