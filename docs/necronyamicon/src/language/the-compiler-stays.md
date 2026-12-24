# The compiler stays

> **Waits for P4.** Patching functions comes with P4, state that survives in `context.state` and embedded files with P5,
> and rerunning `main` in place with P10. This page is the plan of the chapter.

The compiler does not leave when the program starts. It stays attached, and every save changes the program that is
already running, with its state kept.

## What you build

You leave the familiar running under `nya watch` and teach it new tricks while it waits. Its greeting, its moods and its
numbers change under your hands, and it never forgets how hungry it is.

## Sections

1. Start `nya watch`, change a function and see the patch land.
2. Name the safe point, the place in the loop where a patch may go in.
3. Keep what has to survive in `context.state`.
4. Save a file that does not compile, and watch the old program run on.
5. Change a layout, which no patch can carry, and see what a rerun keeps.
6. Know the few things that still need a restart.

## Rests on

- R-016, R-018, R-019, R-029, R-312
- `LANGUAGE_SPEC.md`, Hot reload
- `COMPILER_SPEC.md`, Hot reload (compiler side)
