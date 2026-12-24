# Work that survives a crash

> **Waits for P11.** This page is the plan of the chapter.

Some work takes days and has to finish even when the machine does not. A workflow is ordinary code whose steps are
recorded, so it goes on where it stopped.

## What you build

`scry` indexes a very large archive in the background. You kill it in the middle, start it again and watch it go on.

## Sections

1. Queue a job that is retried until it is done.
2. Write a workflow as a plain function with recorded steps.
3. Take back finished steps when a later one fails.
4. Change the code while old runs are still open.
5. Kill it at every step in a simulation, and see that nothing is lost or done twice.

## Rests on

- R-200, R-224
- `LANGUAGE_SPEC.md`, Every effect through the context
- `LANGUAGE_SPEC.md`, Context
