# A machine inside the compiler

> **Waits for P5.** Constants run on it today. Macros and their native code come with P5. This page is the plan of the
> chapter.

Code that runs while compiling runs on a small machine of the compiler's own, with the sizes of the target. The same
machine is the judge when LLVM and the language disagree.

## What you build

You write a constant that takes a million steps, count the steps, and then exceed the budget to see who is blamed.

## Sections

1. Compile a checked body into bytecode, and read it.
2. Keep memory of the target inside the compiler.
3. Turn a result into a constant that is equal when it looks equal.
4. Compile a macro to native code, and check it against the interpreter.
5. Run a program on the machine and through LLVM, and compare.

## Rests on

- R-077, R-080, R-289, R-345, R-347, R-349
- `COMPILER_SPEC.md`, The compile time interpreter
- `COMPILER_SPEC.md`, Native macros
- `COMPILER_SPEC.md`, Compile time memory
- `LANGUAGE_SPEC.md`, Evaluation
- `COMPILER_SPEC.md`, nya IR
