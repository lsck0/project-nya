# Numbers and shapes

> **Waits for P7.** The first functions of `std/math` come with P3. The section on finding what is near needs
> `std/geometry`, which has no phase of its own yet, and all of `std` is done with P11. This page is the plan of the
> chapter.

Integers trap when they overflow, floats give the same bits on every machine, and vectors are types of the language. The
library adds the functions and the shapes.

## What you build

You draw a map of where `scry` found things, as points, lines and boxes, and find the match closest to another.

## Sections

1. Choose what a division rounds to, by name.
2. Let a number wrap on purpose.
3. Compute with vectors and matrices.
4. Find what is near something, without looking at everything.
5. Compare floats without fooling yourself.

## Rests on

- R-032, R-042, R-045, R-110, R-116, R-372
- `LANGUAGE_SPEC.md`, Vectors and matrices
- `LANGUAGE_SPEC.md`, Scalars and conversions
- `LANGUAGE_SPEC.md`, Built-in operations
- `LANGUAGE_SPEC.md`, Operator functions
- `LANGUAGE_SPEC.md`, Concurrency and I/O
