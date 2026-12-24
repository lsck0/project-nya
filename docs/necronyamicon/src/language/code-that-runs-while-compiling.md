# Code that runs while compiling

> **Waits for P5.** Constants that call functions, structs with type parameters and a first shape in `requires` work
> today. The rest of generic types, reflection, scopes as values and embedded files come with P5, and the rest of shapes
> with P6. This page is the plan of the chapter.

Any function can run while the program is compiled, and types are values there. Tables, generics and generated code need
no second language, because they are ordinary nya that ran early.

## What you build

The familiar's moods move into a table that is computed and checked while compiling. Then the litter becomes a container
you write yourself, for cats or anything else.

## Sections

1. Call a function in a `const` and find its result in the executable.
2. Read a file into the program with `file.embed`.
3. Pass a type to a function and get a type back.
4. Tell the id of a cat from the id of a bowl by a type that nothing stores.
5. Say with `requires` what a type has to offer, and read the error when it does not.
6. Walk the fields of a struct with `meta`, and print any value.
7. Hold a scope as a value, give one parameters, and list what it declares.
8. See the limits. Code that runs early has no clock, no randomness and a budget.

## Rests on

- R-048, R-051, R-052, R-070, R-071, R-072, R-074, R-075, R-077, R-078, R-079, R-082, R-085, R-105, R-223, R-238
- `LANGUAGE_SPEC.md`, Evaluation
- `LANGUAGE_SPEC.md`, Compile time parameters and requirements
- `LANGUAGE_SPEC.md`, Reflection
- `LANGUAGE_SPEC.md`, Generic parameters
- `LANGUAGE_SPEC.md`, Literals
- `LANGUAGE_SPEC.md`, Structs and shapes
- `LANGUAGE_SPEC.md`, Scopes and files
