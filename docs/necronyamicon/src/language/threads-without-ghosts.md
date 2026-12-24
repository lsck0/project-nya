# Threads without ghosts

> **Waits for P9.** This page is the plan of the chapter.

Threads share a value only through a type made for sharing. A test runs them under a schedule drawn from its seed, so a
race that shows up once shows up again.

## What you build

Several cats hunt at the same time and share one bowl. You write the race first, let the simulator find the schedule
that loses food, and then fix it.

## Sections

1. Start a group of threads that ends with its block.
2. Share the bowl through a type marked for it, and read the error when you do not.
3. Find the race under a seeded schedule, and replay it.
4. Use an atomic, and learn which order it promises.
5. Move the hunt onto a pool of jobs.

## Rests on

- R-139, R-202, R-235, R-250, R-297, R-314, R-333
- `LANGUAGE_SPEC.md`, Sharing between threads
- `LANGUAGE_SPEC.md`, Concurrency and I/O
- `LANGUAGE_SPEC.md`, Intrinsics and language hooks
- `LANGUAGE_SPEC.md`, Simulation models
