# Changing a running program

> **Waits for P4.** The rerun of `main` comes with P10. This page is the plan of the chapter.

A watched program calls every function through a table. A patch is new code and a changed entry, put in when no thread
stands in the way.

## What you build

You save one line and follow it through the watcher, the check, the new machine code and the agent in the program, with
the time each one took.

## Sections

1. Go from a save to the one function that changed.
2. Hand new code to the agent inside the program.
3. Wait for every thread to reach a safe point.
4. Refuse a patch, and say why.
5. Test all of it with a program that is simulated as well.

## Rests on

- R-016, R-018, R-019, R-029, R-352, R-353
- `COMPILER_SPEC.md`, Hot reload (compiler side)
- `LANGUAGE_SPEC.md`, Hot reload
