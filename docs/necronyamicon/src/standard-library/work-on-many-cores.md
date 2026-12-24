# Work on many cores

> **Waits for P9.** This page is the plan of the chapter.

Spreading work over cores is easy when the pieces share nothing. The pool runs jobs, and a simulated run picks their
order from a seed.

## What you build

`scry` searches a big folder on every core and prints the same result in the same order each time.

## Sections

1. Split work into jobs and collect the results in order.
2. Give each worker memory of its own.
3. Wait for many files at once without a thread for each.
4. Stop early, and stop cleanly.
5. Prove that the order of the jobs does not change the answer.

## Rests on

- R-139, R-189, R-202, R-314, R-317
- `LANGUAGE_SPEC.md`, Concurrency and I/O
- `LANGUAGE_SPEC.md`, Handles and arenas
- `LANGUAGE_SPEC.md`, Simulation models
