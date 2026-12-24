# Teach the compiler your rules

> **Waits for P5.** Lazy operands and templates work today, see the chapter on syntax. The checks that ship as
> `std/check` come with P7. This page is the plan of the chapter.

A program can read its own code as typed trees, build new code from it, and refuse to compile when a rule of yours is
broken. The build is a program too, and it hears about every declaration as it is checked.

## What you build

You tag each trick of the familiar with `#Trick`, and the program collects them without a list to maintain. Then you
write a check that fails the build when a trick has no documentation.

## Sections

1. Declare a tag, put it on functions and collect them while compiling.
2. Write a macro that returns `meta.Code`, and look at what it expands to.
3. Report an error of your own at the exact place that caused it.
4. Write an `@check` that walks the whole program.
5. Follow the build's message loop from `build.nl`.
6. Make a text literal with a prefix, checked while compiling.

## Rests on

- R-175, R-195, R-243, R-244, R-245, R-246, R-251, R-255, R-260, R-271, R-272, R-274
- `LANGUAGE_SPEC.md`, Typed trees and macros
- `LANGUAGE_SPEC.md`, Checks, diagnostics and the build's message loop
- `LANGUAGE_SPEC.md`, Tags and constructed types
- `LANGUAGE_SPEC.md`, The build's message loop
- `LANGUAGE_SPEC.md`, Literals
- `LANGUAGE_SPEC.md`, Constructed declarations
- `LANGUAGE_SPEC.md`, Every error once, where the reader wrote it
