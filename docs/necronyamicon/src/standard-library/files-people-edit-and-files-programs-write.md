# Files people edit and files programs write

> **Waits for P8.** Reading and writing files alone comes with P7. This page is the plan of the chapter.

A person edits one kind of file, and a program writes another. Both hold plain nya values, and both are checked against
the type that reads them.

## What you build

`scry` gets a settings file you write by hand and an index it writes itself. You then break both files and read what it
says.

## Sections

1. Write a file so that a crash leaves the old one or the new one, never half of one.
2. Read an `.nc` file into a struct, with the place of every mistake.
3. Follow a settings file while the program runs.
4. Write an `.ns` file, change the type later and still read the old one.
5. Speak JSON with programs that expect it.

## Rests on

- R-177, R-224, R-408, R-409, R-410, R-411, R-412
- `LANGUAGE_SPEC.md`, Libraries for services, data and interfaces
- `LANGUAGE_SPEC.md`, Every effect through the context
