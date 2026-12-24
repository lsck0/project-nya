# Seeing what it does

> **Waits for P9.** Logging and profiles come with P7, both across threads with P9 and the crash report with P10. This
> page is the plan of the chapter.

A program you cannot look into cannot be fixed. Every part of the library says what it does, how long it took and what
it holds open.

## What you build

You ask a running `scry` why it is slow. A trace shows where the time went, and a list of open things shows a file it
forgot to close.

## Sections

1. Log a message with its fields, and search for it later.
2. List every file, arena and thread the program holds, with the line that made it.
3. Record a profile and read it as a flame graph.
4. Count things, and write the counts where a tool can read them.
5. Find the last log lines in a crash report.

## Rests on

- R-134, R-208, R-265, R-432
- `LANGUAGE_SPEC.md`, Logging and metrics
- `LANGUAGE_SPEC.md`, Build modes
- `LANGUAGE_SPEC.md`, Debug information, traces and crash reports
