# Talking to C

> **Waits for P8.** Declaring a C function by hand and calling it works today, and `nya bind` writes the binding of a
> simple header. The rest of bindings, the shipped libraries and callbacks come with P8. This page is the plan of the
> chapter.

C is called where it is needed, with a declaration and nothing else. The compiler ships a set of C libraries with their
bindings, and a grant in the build says who may use them.

## What you build

The familiar moves into a database file. You call one function of the C library by hand, then bind a whole header, then
use the SQLite that ships with nya.

## Sections

1. Declare a C function with `@c_import` and call it.
2. Write bindings from a header with `nya bind`.
3. Import a shipped library by its name.
4. Hand C a function of yours to call back.
5. Keep C from hiding effects, and grant it to one module.

## Rests on

- R-057, R-058, R-086, R-130, R-201, R-227, R-303, R-403
- `LANGUAGE_SPEC.md`, C interop
- `LANGUAGE_SPEC.md`, Targets and linking
- `LANGUAGE_SPEC.md`, Scopes and files
- `LANGUAGE_SPEC.md`, Every effect through the context
