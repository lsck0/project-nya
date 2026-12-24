# Letting it out

> **Waits for P8.** `nya build` makes a debug and a release executable for this machine today. `build.nl` comes with P5,
> the build modes for tests with P7, other systems with P8 and the last step of `release` with P10. This page is the
> plan of the chapter.

The build is a nya program, and the result is one executable that needs nothing installed. Every target builds from
every machine.

## What you build

You write a `build.nl` for the familiar and send it to three friends, one on Linux, one on Windows and one with a
browser.

## Sections

1. Describe the program in `build.nl`.
2. Pick a build mode, and see what each one keeps and drops.
3. Build for another system from your own.
4. Read the trust summary of a build, and learn what makes it grow.
5. Import a package by its address, and see where the checkout goes.

## Rests on

- R-008, R-011, R-012, R-013, R-069, R-134, R-285, R-286, R-288, R-341, R-404, R-440
- `LANGUAGE_SPEC.md`, Programs and build.nl
- `LANGUAGE_SPEC.md`, Build modes
- `LANGUAGE_SPEC.md`, Targets and linking
- `COMPILER_SPEC.md`, Backends, linking and targets
- `LANGUAGE_SPEC.md`, Imports and the prelude
- `LANGUAGE_SPEC.md`, What a passing run guarantees
