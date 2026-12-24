# Memory you can see

> **Waits for P9.** A first arena comes with P3, the address checks with P7, and handles, scratch arenas and the leak
> checker with P9. This page is the plan of the chapter.

Memory comes from arenas you name and goes away all at once. No collector runs, and nothing frees behind your back. What
you forget is found by the leak checker and by simulation, not by the type system.

## What you build

The litter grows and shrinks at run time. You give it an arena, hold cats by handles that notice when a cat is gone, and
then leak one on purpose to see who tells you.

## Sections

1. Push into an arena, and reset it when the night is over.
2. Return a value into memory the caller picked.
3. Hold a thing that may disappear by a handle, and see a stale one trap.
4. Tag the function that gives a resource back, and let the tests find what never was.
5. Tell null, zero and absent apart.

## Rests on

- R-187, R-188, R-189, R-254, R-266, R-318, R-328
- `LANGUAGE_SPEC.md`, Handles and arenas
- `LANGUAGE_SPEC.md`, Null and zero
- `LANGUAGE_SPEC.md`, Pointers, null and zero
