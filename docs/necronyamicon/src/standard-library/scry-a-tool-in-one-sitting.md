# Scry, a tool in one sitting

> **Waits for P7.** Single threaded command line programs are what P7 completes. This page is the plan of the chapter.

The library is made of parts that work alone. A command line tool needs four of them, and you can write one before your
tea is cold.

## What you build

You write `scry`, which looks through a folder for a word and prints where it found it. The next chapters change it, and
each one also works without the others.

## Sections

1. Describe the command line as a struct, and get `-help` for free.
2. Walk a folder and read each file.
3. Print matches, and end with a status a script can use.
4. Test the whole tool on a folder that exists only in memory.
5. Look up a symbol with `nya doc`, which this part never repeats.

## Rests on

- R-006, R-178, R-224, R-317, R-423, R-425, R-428
- `PROJECT_SPEC.md`, The base std
- `LANGUAGE_SPEC.md`, Libraries for services, data and interfaces
- `LANGUAGE_SPEC.md`, One executable
- `LANGUAGE_SPEC.md`, Every effect through the context
- `LANGUAGE_SPEC.md`, Concurrency and I/O
