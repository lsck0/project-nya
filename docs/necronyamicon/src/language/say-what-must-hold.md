# Say what must hold

> **Waits for P7.** Clauses on functions and types come with P5, asserts and clauses on a result with P7. The stack
> depth that `nya build` prints comes with P9. This page is the plan of the chapter.

A function says what it needs and what it promises, in one clause beside its signature. The clause is checked while the
program runs, and nobody has to prove anything. Every test and every simulation then checks it for free.

## What you build

The familiar gets rules. A bowl never holds more than fits in it, feeding never makes a cat hungrier, and the program
says at once who broke a rule.

## Sections

1. Write a `requires` clause for what a function needs, and break it.
2. Name the result, and promise something about it.
3. Put a clause on a struct, and see when it is checked.
4. Give a number a type that knows its range.
5. Bound a loop and a recursion with `limit`.
6. Use `assert` in the middle of a function, where no clause can stand.
7. Pick between a clause, an assert and an error that is a value.

## Rests on

- R-054, R-067, R-121, R-154, R-240, R-319
- `LANGUAGE_SPEC.md`, The requires clause
- `LANGUAGE_SPEC.md`, Recursion and bounds
- `LANGUAGE_SPEC.md`, Assertions and traps
- `LANGUAGE_SPEC.md`, Run time predicates in place of proofs
