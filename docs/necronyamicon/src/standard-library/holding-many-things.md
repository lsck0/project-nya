# Holding many things

> **Waits for P7.** Lists come with P5, maps and sets with P7 and handles with P9. This page is the plan of the chapter.

There is one container per job. Which one you need follows from how you ask for things, not from how many there are.

## What you build

`scry` counts words, remembers which files hold them and answers a second question without reading the folder again.

## Sections

1. Pick a list, a map, a set or a table with one value per enum value.
2. Say who pays for the memory of a container.
3. Chain steps over a container, and know when the work is done.
4. Refer to an element by an index or a handle, and not by a pointer that may move.
5. Keep old versions with a container that shares what did not change.

## Rests on

- R-187, R-217, R-226, R-231, R-277, R-379, R-392
- `LANGUAGE_SPEC.md`, Arrays and slices
- `LANGUAGE_SPEC.md`, Loops, iterators and pipelines
- `LANGUAGE_SPEC.md`, Handles and arenas
- `PROJECT_SPEC.md`, The base std
- `LANGUAGE_SPEC.md`, Reflection and induced shapes
