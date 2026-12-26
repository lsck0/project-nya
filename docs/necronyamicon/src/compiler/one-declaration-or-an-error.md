# One declaration or an error

> **Waits for P6.** Overloads by parameter and by return type resolve today; the rest of their rules comes with P6. This
page is the plan of the > chapter.

Every use of a name resolves to exactly one declaration, or it is an error that lists the candidates. A slow and obvious
resolver checks the fast one.

## What you build

You write three functions of one name, predict which one a call picks, and then find a call that picks none.

## Sections

1. Give a literal its type from where it stands.
2. Resolve a call in two passes over the whole expression.
3. Meet a requirement, and read why a type does not.
4. Compare the resolver with the one that tries everything.

## Rests on

- R-033, R-186, R-223, R-261, R-279, R-282, R-313
- `COMPILER_SPEC.md`, Overload and return-type resolution
- `LANGUAGE_SPEC.md`, Overloading
- `LANGUAGE_SPEC.md`, Distinct types
- `LANGUAGE_SPEC.md`, Structs and shapes
- `LANGUAGE_SPEC.md`, Literals
