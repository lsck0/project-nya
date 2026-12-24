# An empty window

> **Waits for P12.** The engine's sources stand in `lib/engine/` already, written ahead of the compiler. They count once
> their tests pass. This page is the plan of the chapter.

A game is functions tagged with the phase they run in, and one call that runs them all. The engine is a library beside
the standard one, so every part of it can be left out.

## What you build

You open a window for Catacombs, put a square in it and steer the square with the keys. The square is the cat, for now.

## Sections

1. Start a program with `app.run`.
2. Give a function to the tick and another to the draw.
3. Read an axis from the keys, the mouse or a gamepad.
4. Write the loop yourself, with the same pieces `app.run` uses.

## Rests on

- R-191, R-206
- `PROJECT_SPEC.md`, `engine`
- `PROJECT_SPEC.md`, Modules in order
- `LANGUAGE_SPEC.md`, Porting nyangine
- `LANGUAGE_SPEC.md`, Startup and shutdown
