# A second backend

> **Waits for P10.** This page is the plan of the chapter.

Shaders take another road from the same checked program. A GPU wants structured control flow, so that backend keeps the
structure the reader wrote.

## What you build

You follow the glowing eyes of the familiar into SPIR-V, and compare what the GPU draws with what the CPU computes.

## Sections

1. Keep loops and branches as regions.
2. Turn an early return into something a GPU accepts.
3. Work out which operations must be equal and which may differ.
4. Report a trap from a shader.

## Rests on

- R-090, R-091, R-094, R-095, R-096
- `COMPILER_SPEC.md`, The SPIR-V backend
- `LANGUAGE_SPEC.md`, One language on the GPU
