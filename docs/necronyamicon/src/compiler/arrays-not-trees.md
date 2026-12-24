# Arrays, not trees

> **Ready.** This page is the plan of the chapter.

The compiler keeps its data in flat arrays and refers to it by small numbers. That is most of why it is fast, and it
makes a stage easy to dump, compare and test.

## What you build

You read the syntax tree of a small file as the arrays it is stored in, and work out by hand which node is whose child.

## Sections

1. Intern a name, and see why the number is enough.
2. Find a node's children in one array.
3. Follow a type from its number to its fields.
4. See how the size of an element is pinned, and what happens when it grows.

## Rests on

- R-003, R-378
- `COMPILER_SPEC.md`, Interned ids and arenas
- `COMPILER_SPEC.md`, Data-oriented layout
- `COMPILER_SPEC.md`, Source layout
- `COMPILER_SPEC.md`, Salsa, with a fence around it
- `COMPILER_SPEC.md`, Tracing
