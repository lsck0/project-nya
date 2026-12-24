# From IR to an executable

> **Ready.** Programs link through the system's C compiler today. The linker inside `nya` and the other targets come
> with P8. This page is the plan of the chapter.

One small IR stands between the language and every backend. It holds each check the language promises, so a backend has
nothing to decide.

## What you build

You read the IR of an addition, find the overflow check in it, and follow that check to the instruction that traps.

## Sections

1. Lower a body into blocks and values.
2. See where a check is made, and where its message is kept.
3. Choose fast code or fast compiling for LLVM.
4. Pass a struct to C the way C expects it.
5. Link the parts into one file that is the same on every run.

## Rests on

- R-011, R-015, R-069, R-121, R-294, R-303, R-347
- `COMPILER_SPEC.md`, nya IR
- `COMPILER_SPEC.md`, Backends, linking and targets
- `LANGUAGE_SPEC.md`, Targets and linking
- `COMPILER_SPEC.md`, Parallelism
- `LANGUAGE_SPEC.md`, Assertions and traps
- `LANGUAGE_SPEC.md`, C interop
