# Syntax is a library

> **Written.** Every program here was checked and run on 2026-12-24.

The compiler of nya knows one branch, `switch`, and one loop, `loop`. It does not know `if`. The `if` you have been
writing is a function in `lib/language/core.nl`, and you can write functions like it. In this chapter you give the
familiar three control forms of its own, look at what the compiler makes of them, and break two of them to see what it
says.

## Reading if

This is the whole of `if`, copied from the prelude.

```nya
pub const (if _ {_}) := fn(condition: b8, $then: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true: $then;
            case false: {};
        }
    };
};
```

The name comes first. `(if _ {_})` is a picture of how the form is written, the word `if`, then an expression, then a
block. An underscore stands for an operand, and `{_}` for one that is a block.

The parameters follow in the same order. `condition` has a plain type, so it is evaluated once, like the argument of any
function. `$then` has the type `meta.Code`, which means the form receives the code itself and decides where it goes and
whether it runs.

The body is one `quote`. It holds the code that a use of the form turns into, and every `$name` in it is replaced by
that operand. A form whose body is a single `quote` is called a template.

One picture has a colon in it, `(if _: _)`. It is for a guard, an `if` that does nothing but leave.

```nya
if count == 0: return .error(.empty);
if let .some(cat) := found: return cat;
```

Behind the colon stands one statement that ends the path, a `return`, a `break`, a `continue` or a call that never
returns. It has no `else` and no value. For everything else `if` keeps its braces.

## Your first form

The familiar should refuse to purr until it was fed. You could write `if not cat.hunger == 0`, but `unless` reads
better, and nya does not have it. So you add it. Save this as `familiar.nl`.

```nya
scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const (unless _ {_}) := fn(condition: b8, $body: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true: {};
            case false: $body;
        }
    };
};

const Familiar := struct {
    name: String;
    hunger: u32;
};

const Familiar.greet := fn(cat: *Familiar) {
    unless cat.hunger == 0 {
        io.println("feed me first");
        return;
    }
    io.println("purr");
};

const main := fn() {
    let mut cat := Familiar.{ name = "Nyarlathotep", hunger = 1 };
    io.println(cat.name);
    cat.greet();
    cat.hunger = 0;
    cat.greet();
};
```

```console
$ nya run familiar.nl
Nyarlathotep
feed me first
purr
```

Look at the `return` inside the block. It leaves `greet`, exactly as it would inside an `if`. The block is no closure
that somebody calls later. It is code, and it stands where the template put it.

You can see that for yourself. The compiler prints what it made of every function when you ask for its `expand` stage.
The dump covers the whole program, the standard library too, and this is the part about `greet`.

```console
$ nya check familiar.nl -compiler_dump expand
familiar.Familiar.greet(*familiar.Familiar) -> void {
    switch cat.hunger == 0 {
        case true: {};
        case false: {
            io.println("feed me first");
            return;
        };
    }
    io.println("purr");
}
```

Nothing of `unless` is left. There is no call and no cost at run time, only the `switch` you could have written by hand.

## A form that owns a loop

Now feed the cat, but at most a given number of times. That is a loop, and loops raise a question that `unless` did not.
When the block says `break`, which loop does it leave.

```nya
scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const (repeat _ {_}) := fn(count: u32, $body: meta.LoopBody) -> meta.Code {
    return quote {
        let mut left: u32 = $count;
        while left > 0 {
            left -= 1;
            $body
        }
    };
};

const main := fn() {
    let mut hunger: u32 = 3;
    let left: u32 = 5;
    repeat left {
        if hunger == 0 {
            io.println("purr");
            break;
        }
        io.println("nom");
        hunger -= 1;
    }
};
```

```console
$ nya run feeding.nl
nom
nom
nom
purr
```

The block has the type `meta.LoopBody` this time. It is code like `meta.Code`, with one promise added. The loop of the
template owns it, so `break` and `continue` in the block mean that loop. Here `break` ends the feeding early, after
three of five rounds.

The program also hides a trap that does not spring. The template has a variable called `left`, and `main` has another
one with the same name. In a language that pastes text, the two would be one, and the loop would count down the wrong
number. In nya a name belongs to the place where it was written. The dump shows the line `let mut left: u32 = left;`
where the template starts its counter from the variable in `main`, and the two never mix. This is called hygiene, and it
is why you can use a form without reading its body first.

## A form with more than one word

A form may have as many words and operands as you like. This cat repeats itself until something changes.

```nya
scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const (chant _ until _ {_}) := fn($line: meta.Code, $done: meta.Code, $body: meta.LoopBody) -> meta.Code {
    return quote {
        loop limit iterations 3 {
            if $done { break; }
            io.println($line);
            $body
        }
    };
};

const main := fn() {
    let mut hunger: u32 = 2;
    chant "feed me" until hunger == 0 { hunger -= 1; }
    io.println("the cat sleeps");
    chant "open the door" until false {}
};
```

```console
$ nya run chant.nl
feed me
feed me
the cat sleeps
open the door
open the door
open the door
open the door
trap: limit at chant.nl:20:5
```

The condition after `until` is `meta.Code`, and it has to be. A plain `b8` would be evaluated once, before the loop, and
the chant would never notice that the cat was fed. As code it is copied into the loop and runs again every round. That
is the choice you make for each operand. Take a plain type when the value is wanted once, and `meta.Code` when the form
decides when it runs, or whether.

The second chant never ends on its own, so the template gives its loop a `limit`. The loop may go back to its start
three times, and the fourth time traps and ends the program with status 101. The trap points at line 20, where you wrote
`chant`, and not into the template.

## Breaking it

A language you can extend is only pleasant when its errors still make sense. There are three easy ways to get a form
wrong.

Misspell it. With `unles` in `familiar.nl`, the compiler still knows that this was meant to be a form, because a word,
an operand and a block can be read without knowing any declaration.

```console
$ nya check familiar.nl
error[N0003]: no form `(unles _ {_})` is declared
  --> familiar.nl:21:5
   |
21 |     unles cat.hunger == 0 {
   |     ^^^^^ this form
   |
   = help: import the scope that declares a form of `unles`, or declare one

check: errors 1
```

Put something wrong into the block. Here `greet` prints `cat.hunger`, a number, where text belongs. The error stands at
your line and does not mention the template at all.

```console
$ nya check familiar.nl
error[N0009]: expected `String`, found `u32`
  --> familiar.nl:22:20
   |
22 |         io.println(cat.hunger);
   |                    ^^^^^^^^^^ of another type
  ::: lib/std/io.nl:10:25
   |
10 | pub const println := fn(text: String) {
   |                         ------------ the parameter it is passed to

check: errors 1
```

Or write `meta.Code` for the block of `repeat`, where `meta.LoopBody` was needed. Now the loop inside the template is
the template's own business, and the `break` in your block does not see it.

```console
$ nya check feeding.nl
error[N0038]: `break` stands outside a loop
  --> feeding.nl:22:13
   |
22 |             break;
   |             ^^^^^ no loop of this function is around it

check: errors 1
```

That error is useful. If you had used `repeat` inside a loop of your own, the `break` would leave your loop, and a form
that is no loop to its reader should behave like that. The type of the operand is how the form says which one it is.

The paths in these outputs are shortened to the file.

## Why it is built this way

The compiler has a small core, and everything else is written in nya on top of it. That has a use for you even if you
never write a form. When you wonder what `while let` does with a `limit`, you can open `lib/language/core.nl` and read
it. Nothing about it is special, and there is no second set of rules for the forms that came with the language.

There is a price, and nya pays it on purpose. Parsing never looks at a declaration, so a form must be readable by its
shape alone. It starts with a word, its blocks stand in braces, and a word that continues it, as `else` does, stands on
the line of the closing brace. You can add words to the language, but you cannot change how it is read. Editors, the
formatter and people who have never seen your form can all still read the file.

## What is still planned

- Operators for your own types, `bowl + bowl` for a struct `Bowl`, are declared the same way, with a name like
  `Bowl.(_ + _)`. They work today and get a chapter of their own.
- `requires` on a template says what its operands must be, so a wrong use fails at the use with your message. It comes
  with P5.
- Macros that run code while compiling, instead of copying one `quote`, come with P5. They are the subject of
  [Teach the compiler your rules](teach-the-compiler.md).
- `nya query expand` will show the expansion of one place, without the dump of a whole program. It comes with P5.

## Try it

- Write `(until _ {_})`, a loop that runs until its condition holds. Decide first which type each of its two operands
  needs.
- Give `unless` an `else`. It is a second declaration, and `(if _ {_} else _)` in `lib/language/core.nl` shows its name.

## Rests on

- R-067, R-192, R-255, R-267, R-268, R-270, R-271, R-275
- `LANGUAGE_SPEC.md`, Operator functions
- `LANGUAGE_SPEC.md`, Built-in operations
- `LANGUAGE_SPEC.md`, Loops, iterators and pipelines
- `LANGUAGE_SPEC.md`, Typed trees and macros
- `LANGUAGE_SPEC.md`, Recursion and bounds
- `LANGUAGE_SPEC.md`, Option, Result and early return
