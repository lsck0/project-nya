# A thousand bad nights from one seed

> **Waits for P7.** Simulated threads, and the shrinking of a failing run, come with P9. This page is the plan of the
> chapter.

Because every effect crosses `context`, a test can hand the program a simulated computer, break it on purpose and replay
the break from its seed. This is the main way nya programs are tested.

## What you build

The familiar lives through a thousand nights in which the disk fills up, writes vanish and the power goes out. One of
them loses the cat's dinner. You replay that night, find the bug and keep the night as a test.

## Sections

1. Run the familiar on `sim.platform` with one kind of fault.
2. Write a model from actions, faults and checks, each with a weight.
3. State what must always hold as an `#invariant`.
4. Read a failing seed, and replay it until you understand it.
5. Let the run shrink itself to the few steps that matter, and commit them.
6. End the faults early, so that the last steps show the program recovers.
7. Know what a green run says, and what it does not.

## Rests on

- R-135, R-224, R-264, R-314, R-321, R-322, R-332, R-339
- `LANGUAGE_SPEC.md`, Simulation models
- `LANGUAGE_SPEC.md`, What a passing run guarantees
- `LANGUAGE_SPEC.md`, Every effect through the context
