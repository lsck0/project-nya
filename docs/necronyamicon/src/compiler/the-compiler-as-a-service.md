# The compiler as a service

> **Waits for P5.** `nya lsp` answers an editor today. Queries with expansions and `nya mcp` come with P5. This page is
> the plan of the chapter.

An editor, a script and an agent ask the compiler the same questions and get the same answers, because all of them reach
the same database.

## What you build

You ask one question three ways, by hovering in Neovim, on the command line and through an agent's tool.

## Sections

1. Serve hovers, completions and hints from what is already checked.
2. Ask with `nya query`, and read the answer as JSON.
3. Answer while a person is still typing.
4. Give an agent the tools a person has, and no more.

## Rests on

- R-005, R-081, R-312, R-340, R-351, R-402, R-437, R-438, R-439
- `COMPILER_SPEC.md`, LSP and the tool surface
- `LANGUAGE_SPEC.md`, One executable
- `LANGUAGE_SPEC.md`, Evaluation
- `LANGUAGE_SPEC.md`, Hot reload
- `LANGUAGE_SPEC.md`, Every error once, where the reader wrote it
