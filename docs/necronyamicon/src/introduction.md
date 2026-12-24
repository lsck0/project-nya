# The Necronyamicon

> That is not dead which can be patched in place, and with strange saves even main may run again.

This is the book of nya, a language built to be simulated. A nya program is a function from its inputs to its outputs.
Everything it does to the world goes through one value called `context`, so a test can hand it a world that lies, and a
run that went wrong can be played again from its seed. The compiler stays beside the running program and patches it on
every save. Most of what other languages build in, `if` among it, is library code you can read, copy and change.

That is the design, and part of it runs. Today the compiler checks, builds and runs programs, and `if` is library code
already. Patching a running program comes with phase P4, `context` with P5 and the simulated world with P7.

Older books of this kind drove their readers mad by explaining too much at once. This one tries the opposite. You build
something in every chapter, and each chapter explains one idea with it.

## The four parts

The first part is the language. You write a familiar, a cat that lives in the terminal, and it grows with every chapter.
It starts as one file and ends as a program that survives a failing disk, changes while it runs and has glowing eyes
drawn by the GPU.

The second part is the standard library. It is ordered by what you want to get done, reading a folder, keeping a
setting, serving a page. You start with `scry`, a small tool that searches files.

The third part is the engine. You make Catacombs, a game about a cat in a dungeon, from an empty window to a world that
two people share.

The fourth part is the compiler. You follow one line of nya down to what LLVM makes of it, then read how each stage
works, and at the end you change one.

## What this book leaves out

The book explains ideas and shows how to use them. It does not list every symbol. The signature, the documentation and
the examples of a symbol come from its source through `nya doc`, which is planned for P2, and nothing of that is copied
here. The exact rules are in the three specs beside this book, `LANGUAGE_SPEC.md`, `COMPILER_SPEC.md` and
`PROJECT_SPEC.md`. An id such as `R-224` names a requirement in one of them.

## Most of it is a plan

The compiler is young, so most chapters are a page that says what the chapter will teach and what it waits for. A line
under each title says where the chapter stands.

- **Written** means the chapter is done, and every program in it was checked and run.
- **Ready** means the compiler can already do what the chapter needs, and nobody has written it yet.
- **Waits** names the phase that has to land first. Everything on such a page is planned and may still change.

The phases, `P0` to `P13`, are those of `PROJECT_SPEC.md`. [The order of writing](writing-order.md) shows which chapter
comes with which phase, and holds the rules for whoever writes them.

If you want to see what a finished chapter reads like, start with
[Syntax is a library](language/syntax-is-a-library.md).
