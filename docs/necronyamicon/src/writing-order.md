# The order of writing

A chapter is written when the phase it waits for has landed, and not before. A page that describes what nobody can run
is a page that somebody has to rewrite.

| when     | chapter                                                                                                      | part             |
| :------- | :----------------------------------------------------------------------------------------------------------- | :--------------- |
| written  | [Syntax is a library](language/syntax-is-a-library.md)                                                       | language         |
| now      | [A familiar in one file](language/a-familiar-in-one-file.md)                                                 | language         |
| now      | [State is plain data](language/state-is-plain-data.md)                                                       | language         |
| now      | [Errors are values](language/errors-are-values.md)                                                           | language         |
| now      | [Follow one line down](compiler/follow-one-line-down.md)                                                     | compiler         |
| now      | [Arrays, not trees](compiler/arrays-not-trees.md)                                                            | compiler         |
| now      | [From IR to an executable](compiler/from-ir-to-an-executable.md)                                             | compiler         |
| now      | [One cause, one error](compiler/one-cause-one-error.md)                                                      | compiler         |
| now      | [A compiler in a bad mood](compiler/a-compiler-in-a-bad-mood.md)                                             | compiler         |
| now      | [Fast, and kept fast](compiler/fast-and-kept-fast.md)                                                        | compiler         |
| now      | [Change one thing](compiler/change-one-thing.md)                                                             | compiler         |
| with P4  | [The compiler stays](language/the-compiler-stays.md)                                                         | language         |
| with P4  | [Ask once](compiler/ask-once.md)                                                                             | compiler         |
| with P4  | [Changing a running program](compiler/changing-a-running-program.md)                                         | compiler         |
| with P5  | [Code that runs while compiling](language/code-that-runs-while-compiling.md)                                 | language         |
| with P5  | [Teach the compiler your rules](language/teach-the-compiler.md)                                              | language         |
| with P5  | [Reading and writing text](standard-library/reading-and-writing-text.md)                                     | standard library |
| with P5  | [A machine inside the compiler](compiler/a-machine-inside-the-compiler.md)                                   | compiler         |
| with P5  | [The build that listens](compiler/the-build-that-listens.md)                                                 | compiler         |
| with P5  | [The compiler as a service](compiler/the-compiler-as-a-service.md)                                           | compiler         |
| with P6  | [One declaration or an error](compiler/one-declaration-or-an-error.md)                                       | compiler         |
| with P7  | [Say what must hold](language/say-what-must-hold.md)                                                         | language         |
| with P7  | [The world comes in through one door](language/the-world-comes-through-one-door.md)                          | language         |
| with P7  | [A thousand bad nights from one seed](language/a-thousand-bad-nights.md)                                     | language         |
| with P7  | [Tests that look for trouble](language/tests-that-look-for-trouble.md)                                       | language         |
| with P7  | [Scry, a tool in one sitting](standard-library/scry-a-tool-in-one-sitting.md)                                | standard library |
| with P7  | [Holding many things](standard-library/holding-many-things.md)                                               | standard library |
| with P7  | [Time and chance](standard-library/time-and-chance.md)                                                       | standard library |
| with P7  | [Numbers and shapes](standard-library/numbers-and-shapes.md)                                                 | standard library |
| with P7  | [Fakes that lie on purpose](standard-library/fakes-that-lie.md)                                              | standard library |
| with P8  | [Talking to C](language/talking-to-c.md)                                                                     | language         |
| with P8  | [Letting it out](language/letting-it-out.md)                                                                 | language         |
| with P8  | [Files people edit and files programs write](standard-library/files-people-edit-and-files-programs-write.md) | standard library |
| with P9  | [Memory you can see](language/memory-you-can-see.md)                                                         | language         |
| with P9  | [Threads without ghosts](language/threads-without-ghosts.md)                                                 | language         |
| with P9  | [Seeing what it does](standard-library/seeing-what-it-does.md)                                               | standard library |
| with P9  | [Work on many cores](standard-library/work-on-many-cores.md)                                                 | standard library |
| with P10 | [One language on the GPU](language/one-language-on-the-gpu.md)                                               | language         |
| with P10 | [When it breaks anyway](language/when-it-breaks-anyway.md)                                                   | language         |
| with P10 | [A second backend](compiler/a-second-backend.md)                                                             | compiler         |
| with P11 | [A page and a table](standard-library/a-page-and-a-table.md)                                                 | standard library |
| with P11 | [Work that survives a crash](standard-library/work-that-survives-a-crash.md)                                 | standard library |
| with P11 | [Secrets and who may see them](standard-library/secrets-and-who-may-see-them.md)                             | standard library |
| with P11 | [Letting others drive](standard-library/letting-others-drive.md)                                             | standard library |
| with P12 | [An empty window](engine/an-empty-window.md)                                                                 | engine           |
| with P12 | [The frame that never stops](engine/the-frame-that-never-stops.md)                                           | engine           |
| with P12 | [Drawing in the plane](engine/drawing-in-the-plane.md)                                                       | engine           |
| with P12 | [A world of rows](engine/a-world-of-rows.md)                                                                 | engine           |
| with P12 | [Things that fall and follow](engine/things-that-fall-and-follow.md)                                         | engine           |
| with P12 | [Rules and talk](engine/rules-and-talk.md)                                                                   | engine           |
| with P12 | [Sounds from numbers](engine/sounds-from-numbers.md)                                                         | engine           |
| with P12 | [An interface without a tree](engine/an-interface-without-a-tree.md)                                         | engine           |
| with P12 | [A past you can visit](engine/a-past-you-can-visit.md)                                                       | engine           |
| with P12 | [Two cats, one dungeon](engine/two-cats-one-dungeon.md)                                                      | engine           |
| with P12 | [Down into the third dimension](engine/down-into-the-third-dimension.md)                                     | engine           |
| with P13 | [Giving it to players](engine/giving-it-to-players.md)                                                       | engine           |

Within one row group the order is that of the book. The line under a chapter's title says more, such as a section that
waits longer than the rest. When a phase lands, its rows are the work list, and both places change with the chapter.

## Rules for authors

These hold for every chapter, and [Syntax is a library](language/syntax-is-a-library.md) shows them applied.

- Start from what the reader wants to do, and explain one idea with it. The specs are ordered by feature, and this book
  is not.
- Build something. In the first part it is the familiar, and each chapter takes it over from the one before. The other
  parts have `scry`, Catacombs and the compiler itself.
- Show whole programs. A block that starts with `scope main;` is a complete file. Check it, run it and format it with
  `nya format`, then paste what it printed. Shorten nothing but paths, and say so.
- Show a mistake and its error in every chapter. If the error does not help, fix the compiler first.
- Mark what does not exist yet as planned, with its phase, in a section of its own at the end.
- Leave the reference to `nya doc`, R-006. The second part explains which tool fits a job and how the tools work
  together. It names a function where it uses it, and it never lists the members of a module or repeats a signature.
- Leave the rules to the specs. Name each requirement and the section it stands in under **Rests on**, and explain the
  idea in your own words.
- Write short sentences with plain words. The jokes belong in names and openings, never in an explanation.

A written chapter opens with **Written** and the date its programs last ran. A change of the language that breaks one of
its programs changes the chapter in the same commit.
