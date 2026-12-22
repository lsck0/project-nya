//! The seeded choice-sequence generator of valid programs over the P1a core, PROJECT_SPEC, Week 2. Every decision is
//! one choice below a bound, drawn from a seed and recorded, or read back from a sequence, so a program replays from
//! its choices and the reducer shrinks them, COMPILER_SPEC, Fuzzing. Spacing and line breaks are drawn only where
//! they change no token or form, so formatting may rewrite them freely.

use harness::sim::Random;

/// Names long enough that some lists and pipelines pass 120 columns.
const NAMES: &[&str] = &["a", "count", "items", "total_weight", "entity_health_threshold", "value", "x"];
const OPERATORS: &[&str] = &["+", "-", "*", "==", "<", "and", "or", "|>", "..", "<<", "%"];
/// The most declarations, statements of a block, operators of a chain and items of a list a program holds.
const DECLARATIONS_MAX: u32 = 6;
const STATEMENTS_MAX: u32 = 3;
const OPERATORS_MAX: u32 = 3;
const LIST_ITEMS_MAX: u32 = 8;
/// The deepest statement and operand nesting a program reaches.
const STATEMENT_DEPTH_MAX: u32 = 4;
const OPERAND_DEPTH_MAX: u32 = 5;

/// A generated program and the choices that give it back through `program_replay`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Program {
    pub text: Vec<u8>,
    pub choices: Vec<u32>,
}

/// A program drawn from `random`, its choices recorded.
pub fn program_generate(random: &mut Random) -> Program {
    let mut generator = Generator::new(Chooser::Random { random, choices: Vec::new() });
    generator.program();
    let text = generator.output.into_bytes();
    let choices = match generator.chooser {
        Chooser::Random { choices, .. } => choices,
        Chooser::Replay { .. } => Vec::new(),
    };
    Program { text, choices }
}

/// The program a choice sequence gives. A choice past the sequence's end reads 0, the smallest option, and one at
/// or past its bound, as after a deletion moved it, reads modulo the bound, so every sequence gives a program and the
/// reducer's deletions keep most of what follows them.
pub fn program_replay(choices: &[u32]) -> Vec<u8> {
    let mut generator = Generator::new(Chooser::Replay { choices, position: 0 });
    generator.program();
    generator.output.into_bytes()
}

/// Where the choices come from.
enum Chooser<'source> {
    Random { random: &'source mut Random, choices: Vec<u32> },
    Replay { choices: &'source [u32], position: usize },
}

impl Chooser<'_> {
    /// A choice below `bound`, which is at least 1; option 0 is always the smallest.
    fn choose(&mut self, bound: u32) -> u32 {
        match self {
            Self::Random { random, choices } => {
                let choice = random.below(u64::from(bound)) as u32;
                choices.push(choice);
                choice
            }
            Self::Replay { choices, position } => {
                let choice = choices.get(*position).copied().unwrap_or(0);
                *position += 1;
                choice % bound
            }
        }
    }
}

struct Generator<'source> {
    chooser: Chooser<'source>,
    output: String,
    statement_depth: u32,
    operand_depth: u32,
}

impl<'source> Generator<'source> {
    fn new(chooser: Chooser<'source>) -> Self {
        Self { chooser, output: String::new(), statement_depth: 0, operand_depth: 0 }
    }

    fn choose(&mut self, bound: u32) -> u32 {
        self.chooser.choose(bound)
    }

    fn pick(&mut self, items: &[&'static str]) -> &'static str {
        items[self.choose(items.len() as u32) as usize]
    }

    /// True with `per_mille` in a thousand from a seed; a replayed 0 is false.
    fn chance(&mut self, per_mille: u32) -> bool {
        self.choose(1000) >= 1000 - per_mille
    }

    /// Whether a run of `count` items takes one more, at most `max`: each item is one choice before it, so the reducer
    /// deletes an item by deleting its run of choices.
    fn another(&mut self, count: u32, max: u32, per_mille: u32) -> bool {
        count < max && self.chance(per_mille)
    }

    fn push(&mut self, text: &str) {
        self.output.push_str(text);
    }

    /// A space, or a line break or two spaces where either changes nothing.
    fn gap(&mut self) {
        let text = match self.choose(10) {
            8 => "\n",
            9 => "  ",
            _ => " ",
        };
        self.push(text);
    }

    fn name(&mut self) {
        let name = self.pick(NAMES);
        self.push(name);
    }

    fn program(&mut self) {
        if self.chance(300) {
            self.push("//! generated\n");
        }
        self.push("scope main;\n");
        let mut count = 0;
        while count == 0 || self.another(count, DECLARATIONS_MAX, 700) {
            count += 1;
            if self.chance(300) {
                self.push("\n");
            }
            if self.chance(200) {
                self.push("// note\n");
            }
            self.declaration();
        }
    }

    fn declaration(&mut self) {
        match self.choose(4) {
            0 => {
                self.push("const ");
                self.name();
                self.push(" := ");
                self.expression();
                self.push(";");
                if self.chance(200) {
                    self.push("  // trailing");
                }
                self.push("\n");
            }
            1 => {
                self.push("const ");
                self.name();
                self.push(": u32 =");
                self.gap();
                self.expression();
                self.push(";\n");
            }
            2 => {
                self.push("const S := struct { ");
                self.name();
                self.push(": u32; }");
                if self.chance(300) {
                    self.push("\nrequires ");
                    self.expression();
                }
                self.push(";\n");
            }
            _ => self.function(),
        }
    }

    fn function(&mut self) {
        self.push("const f := fn(");
        self.list(|generator| {
            generator.name();
            generator.push(": u32");
        });
        self.push(")");
        if self.chance(500) {
            self.push(" -> u32");
        }
        if self.chance(300) {
            self.push(" requires ");
            self.expression();
        }
        if self.chance(200) {
            self.push(" limit depth 8");
        }
        self.push(" {\n");
        self.statements();
        self.push("};\n");
    }

    fn statements(&mut self) {
        let mut count = 0;
        while self.another(count, STATEMENTS_MAX, 600) {
            count += 1;
            self.statement();
        }
    }

    fn statement(&mut self) {
        self.statement_depth += 1;
        let nested = self.statement_depth < STATEMENT_DEPTH_MAX;
        match self.choose(7) {
            0 => {
                self.call();
                self.push(";\n");
            }
            1 => {
                self.push("let mut ");
                self.name();
                self.push(" := ");
                self.expression();
                self.push(";\n");
            }
            2 => {
                self.name();
                self.push(" += ");
                self.expression();
                self.push(";\n");
            }
            3 => {
                self.push("return ");
                self.expression();
                self.push(";\n");
            }
            4 if nested => {
                self.push("if ");
                self.expression_in_form();
                self.push(" {\n");
                self.statements();
                self.push("}");
                if self.chance(500) {
                    self.push(" else {\n");
                    self.statements();
                    self.push("}");
                }
                self.push("\n");
            }
            5 if nested => {
                self.push("for ");
                self.name();
                self.push(" in ");
                self.expression_in_form();
                self.push(" {\n");
                self.statements();
                self.push("}\n");
            }
            6 if nested => {
                self.push("switch ");
                self.name();
                self.push(" {\ncase .");
                self.name();
                self.push(" { ");
                self.expression();
                self.push(" }\ncase _ {}\n}\n");
            }
            _ => {
                self.call();
                self.push(";\n");
            }
        }
        self.statement_depth -= 1;
    }

    /// An operand chain whose operands never start with `{`, so it can stand before a form's block.
    fn expression_in_form(&mut self) {
        self.name();
        if self.chance(500) {
            self.push(" < ");
            self.operand();
        }
    }

    fn expression(&mut self) {
        self.operand();
        let mut count = 0;
        while self.another(count, OPERATORS_MAX, 600) {
            count += 1;
            let operator = self.pick(OPERATORS);
            self.gap();
            self.push(operator);
            self.gap();
            self.operand();
        }
    }

    fn operand(&mut self) {
        self.operand_depth += 1;
        let nested = self.operand_depth < OPERAND_DEPTH_MAX;
        match self.choose(9) {
            0 => {
                let number = self.choose(1000).to_string();
                self.push(&number);
            }
            1 => self.push("\"text\""),
            2 => {
                self.push("-");
                self.name();
            }
            3 => {
                self.name();
                self.push("!");
            }
            4 if nested => self.call(),
            5 if nested => {
                self.push(".{ ");
                self.list(|generator| generator.expression());
                self.push(" }");
            }
            6 if nested => {
                self.push("(");
                self.expression();
                self.push(")");
            }
            7 if nested => {
                self.push("fn(");
                self.name();
                self.push(") ");
                self.name();
            }
            _ => {
                self.name();
                if self.chance(300) {
                    self.push(".");
                    self.name();
                }
            }
        }
        self.operand_depth -= 1;
    }

    fn call(&mut self) {
        self.name();
        self.push(".");
        self.name();
        self.push("(");
        self.list(|generator| generator.expression());
        self.push(")");
    }

    /// Up to eight items split by `,`, a trailing one sometimes, line breaks drawn between them.
    fn list(&mut self, mut item: impl FnMut(&mut Self)) {
        let mut count = 0;
        while self.another(count, LIST_ITEMS_MAX, 800) {
            if count > 0 {
                self.push(",");
                self.gap();
            }
            count += 1;
            item(self);
        }
        if count > 0 && self.chance(200) {
            self.push(",");
        }
    }
}

#[cfg(test)]
mod tests {
    use harness::sim::Seed;

    use super::*;

    #[test]
    fn replay_gives_the_generated_program_back() {
        for seed in 0..64 {
            let program = program_generate(&mut Random::from_seed(Seed(seed)));
            assert_eq!(program_replay(&program.choices), program.text, "seed {seed}");
        }
    }

    #[test]
    fn the_empty_sequence_gives_the_smallest_program() {
        assert_eq!(program_replay(&[]), b"scope main;\nconst a := 0;\n");
    }

    #[test]
    fn a_choice_past_its_bound_reads_modulo_it() {
        assert_eq!(program_replay(&[1000, 6]), program_replay(&[0, 0]));
    }
}
