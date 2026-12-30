# State is plain data

> **Ready.** A switch over a union that misses a case is refused today, with a help that names the case. The rest of
> patterns comes with P5 and P6. This page is the plan of the chapter.

A program is data and functions that change it. The data is structs, unions and arrays with nothing hidden in them, and
a function takes many of a thing as easily as one.

## What you build

The familiar gets a mood that follows from its hunger, and then it gets company. A whole litter is fed by one function
that walks an array.

## Sections

1. Give a struct fields and defaults, and leave a field out to see what the compiler says.
2. Model the mood as a union whose variants carry their own data.
3. Take the mood apart with `switch`, `if let` and patterns.
4. Walk an array and a slice of cats, by reading pointer and by writing pointer.
5. Forget a case, and let the compiler name it.
6. Use an enum where a variant carries nothing.
7. Give hunger a `distinct` type, so that nobody adds it to an age.
8. Line up two names of a different length, `position_x` over `size\    _x`. The backslash and its spaces are no part of
   the name.

## Rests on

- R-028, R-033, R-037, R-044, R-046, R-047, R-059, R-102, R-113, R-117, R-118, R-122, R-211, R-212, R-277
- `LANGUAGE_SPEC.md`, Enums, unions, tuples and patterns
- `LANGUAGE_SPEC.md`, Structs and shapes
- `LANGUAGE_SPEC.md`, Pointers, slices and `mut`
- `LANGUAGE_SPEC.md`, Arrays and slices
- `LANGUAGE_SPEC.md`, Visibility
- `LANGUAGE_SPEC.md`, Distinct types
- `LANGUAGE_SPEC.md`, Loops, iterators and pipelines
- `LANGUAGE_SPEC.md`, Literals
- `LANGUAGE_SPEC.md`, Pointers, null and zero
