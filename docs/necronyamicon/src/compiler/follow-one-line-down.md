# Follow one line down

> **Ready.** Every stage named here has a dump today. This page is the plan of the chapter.

The compiler is a row of stages, and each one can print what it holds. Reading those dumps in order is the shortest way
to understand it.

## What you build

You take the program that prints `hello, world` and follow its one line from its bytes to the LLVM IR that is left after
the passes, with a command per stage. The machine code itself has no dump.

## Sections

1. Read the tokens and the tree of one line.
2. See the files it pulls in, and which declarations of them it uses.
3. Watch operators fold and forms expand.
4. Read the checked body, with a type on every expression.
5. Read the IR, then what LLVM gets, then what its passes leave.
6. Write a trace of the whole run, and open it.

## Rests on

- R-267, R-347, R-378
- `COMPILER_SPEC.md`, Pipeline and data structures
- `COMPILER_SPEC.md`, Tracing
- `COMPILER_SPEC.md`, nya IR
- `LANGUAGE_SPEC.md`, Option, Result and early return
