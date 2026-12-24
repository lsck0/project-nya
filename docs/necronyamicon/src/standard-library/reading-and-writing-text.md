# Reading and writing text

> **Waits for P5.** Strings and their functions come with P3, `f"..."` with P5, and reading a type of your own from text
> with P7. This page is the plan of the chapter.

Text is always valid UTF-8, and a string is a view of bytes that somebody else holds. Building text is a job of its own,
with its own type.

## What you build

`scry` learns to ignore case, shows the line around a match and marks the word in it.

## Sections

1. Walk a string by bytes and by characters, and know why their counts differ.
2. Split, trim and search without copying.
3. Format values into text, and give a type of yours a format.
4. Read a value back from text, and say where it went wrong.

## Rests on

- R-107, R-108, R-109, R-112, R-209, R-234, R-281
- `LANGUAGE_SPEC.md`, Strings and characters
- `LANGUAGE_SPEC.md`, Structs and shapes
