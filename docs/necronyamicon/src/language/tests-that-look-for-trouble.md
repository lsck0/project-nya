# Tests that look for trouble

> **Waits for P7.** Mutation testing and tests of threads come with P9. This page is the plan of the chapter.

A test is a function with a tag, in any file. The better tests do not check the case you thought of. They search for the
one you did not.

## What you build

You test the familiar's save file. First with one example, then with a property that holds for every cat, then with a
fuzzer that looks for a file no cat would write.

## Sections

1. Tag a function with `#test` and run it with `nya test`.
2. State a property, and let the library draw the values.
3. Shrink a failing value to the smallest one that still fails.
4. Let the clauses of a function be its test, and write no other.
5. Fuzz the reader of the save file, guided by coverage.
6. Expect a trap with `#traps`.
7. Turn a documentation example into a test, and a slow function into a `#bench`.

## Rests on

- R-009, R-166, R-167, R-168, R-207, R-320, R-323, R-371
- `LANGUAGE_SPEC.md`, Tests
- `LANGUAGE_SPEC.md`, Property tests and fuzzing
- `LANGUAGE_SPEC.md`, Benchmarks
