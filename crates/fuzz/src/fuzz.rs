//! The in-tree seeded byte mutator over a corpus, run by `cargo test` on stable for a fixed count.
//!
//! Each input starts from a corpus entry drawn by the seed and takes one to `MUTATIONS_MAX` mutations: a bit flip, a
//! byte inserted, deleted or replaced, a splice of a piece of another entry, or a token-shaped piece inserted. Inputs
//! are made in batches, flat in one byte array, and run on a watched thread, `harness::jobs::watched_run`, so a hang is
//! a finding and the run goes on.

use std::sync::Arc;

use frontend::syntax::TokenKind;
use harness::jobs::watched_run;
use harness::log::Level;
use harness::sim::{Clock, Random, Seed};

pub struct MutationRun {
    pub seed: Seed,
    pub inputs: u64,
    pub corpus: Vec<Vec<u8>>,
    /// An input running longer is a hang: a finding, and the run goes on.
    pub input_ns_limit: u64,
}

/// An input whose run panicked or hung, with the panic's message or the hang's duration.
pub struct Finding {
    pub input: Vec<u8>,
    pub message: String,
}

pub struct MutationReport {
    pub inputs: u64,
    pub findings: Vec<Finding>,
    /// The longest one input took, by `clock`.
    pub slowest_ns: u64,
}

/// Inputs made and run per watched run.
const BATCH_INPUTS: u64 = 4096;
/// The longest input the mutator makes; an insertion past it is skipped.
pub const INPUT_BYTES_MAX: usize = 4096;
/// A batch's starting bytes per input: the mean input over the hello corpus measured 126 bytes, rounded up.
const INPUT_BYTES_MEAN: usize = 128;
/// The most mutations one input takes.
pub const MUTATIONS_MAX: u64 = 8;
/// The longest run of bytes one deletion removes and one splice copies.
const DELETE_BYTES_MAX: u64 = 4;
const SPLICE_BYTES_MAX: u64 = 64;
/// The longest run of digits one insertion writes.
const DIGITS_MAX: u64 = 24;

/// Token-shaped pieces beside the keywords: comments, quotes and escapes, number forms, operators, brackets, whitespace
/// and bytes at the edges of UTF-8.
const PIECES: &[&[u8]] = &[
    b"//",
    b"///",
    b"//!",
    b"/*",
    b"*/",
    b"\"",
    b"'",
    b"\\",
    b"\\n",
    b"a\\ _b",
    b"\\  ",
    b"\\u{",
    b"\\x",
    b"0x",
    b"0b",
    b"0o",
    b"1.5e10",
    b"1e",
    b"0.",
    b"_",
    b"..",
    b"..=",
    b"...",
    b":=",
    b":>",
    b"::",
    b"=",
    b"==",
    b"->",
    b"=>",
    b"{",
    b"}",
    b"(",
    b")",
    b"[",
    b"]",
    b"{_}",
    b";",
    b",",
    b":",
    b".",
    b"@",
    b"#",
    b"$",
    b"+",
    b"-",
    b"*",
    b"/",
    b"%",
    b"!",
    b"?",
    b"&",
    b"|",
    b"^",
    b"~",
    b"<",
    b">",
    b"<<",
    b">>",
    b" ",
    b"\t",
    b"\n",
    b"\r\n",
    b"\r",
    b"\0",
    b"\xef\xbb\xbf",
    b"\xc3\xa9",
    b"\xe2\x82\xac",
    b"\xf0\x9f\x98\xba",
    b"\x80",
    b"\xc3",
    b"\xff",
    b"scope main;\n",
    b"c\"",
    b"r\"",
];

#[derive(Clone, Copy)]
enum Mutation {
    BitFlip,
    ByteInsert,
    ByteDelete,
    ByteReplace,
    Splice,
    TokenInsert,
    DigitsInsert,
}

const MUTATIONS: [Mutation; 7] = [
    Mutation::BitFlip,
    Mutation::ByteInsert,
    Mutation::ByteDelete,
    Mutation::ByteReplace,
    Mutation::Splice,
    Mutation::TokenInsert,
    Mutation::DigitsInsert,
];

/// One batch of inputs, flat: input `index` is `bytes[ends[index - 1]..ends[index]]`.
#[derive(Default, PartialEq, Eq, Debug)]
pub struct Batch {
    bytes: Vec<u8>,
    ends: Vec<u32>,
}

impl Batch {
    pub fn count(&self) -> usize {
        self.ends.len()
    }

    pub fn input(&self, index: usize) -> &[u8] {
        let start = index.checked_sub(1).map_or(0, |previous| self.ends[previous] as usize);
        &self.bytes[start..self.ends[index] as usize]
    }
}

/// The seeded mutator: the same seed and corpus give the same inputs.
pub struct Mutator<'corpus> {
    random: Random,
    corpus: &'corpus [Vec<u8>],
    input: Vec<u8>,
}

impl<'corpus> Mutator<'corpus> {
    pub fn new(seed: Seed, corpus: &'corpus [Vec<u8>]) -> Self {
        Self { random: Random::from_seed(seed), corpus, input: Vec::with_capacity(INPUT_BYTES_MAX) }
    }

    /// The next `count` inputs.
    pub fn batch(&mut self, count: usize) -> Batch {
        let mut batch = Batch { bytes: Vec::with_capacity(count * INPUT_BYTES_MEAN), ends: Vec::with_capacity(count) };
        for _ in 0..count {
            self.input_next();
            batch.bytes.extend_from_slice(&self.input);
            let end = u32::try_from(batch.bytes.len());
            batch.ends.push(end.unwrap_or_else(|_| panic!("a batch of {count} inputs passes 4 GiB")));
        }
        batch
    }

    /// Makes the next input in `self.input`: a corpus entry, mutated.
    fn input_next(&mut self) {
        self.input.clear();
        self.random.step_next();
        if let Some(entry) = self.entry_draw() {
            let length = entry.len().min(INPUT_BYTES_MAX);
            self.input.extend_from_slice(&entry[..length]);
        }
        let mutations = 1 + self.random.below(MUTATIONS_MAX);
        for _ in 0..mutations {
            let mutation = MUTATIONS[self.draw(MUTATIONS.len())];
            self.mutate(mutation);
        }
    }

    fn mutate(&mut self, mutation: Mutation) {
        let length = self.input.len();
        match mutation {
            Mutation::BitFlip if length > 0 => {
                let position = self.draw(length);
                self.input[position] ^= 1 << self.random.below(8);
            }
            Mutation::ByteInsert => {
                let byte = self.byte_draw();
                self.insert(&[byte]);
            }
            Mutation::ByteDelete if length > 0 => {
                let start = self.draw(length);
                let count = 1 + self.draw(DELETE_BYTES_MAX as usize);
                self.input.drain(start..(start + count).min(length));
            }
            Mutation::ByteReplace if length > 0 => {
                let position = self.draw(length);
                self.input[position] = self.byte_draw();
            }
            Mutation::Splice => {
                let Some(entry) = self.entry_draw() else { return };
                if entry.is_empty() {
                    return;
                }
                let start = self.draw(entry.len());
                let count = 1 + self.draw(SPLICE_BYTES_MAX as usize);
                self.insert(&entry[start..(start + count).min(entry.len())]);
            }
            Mutation::TokenInsert => {
                let keywords = TokenKind::KEYWORD_TEXTS;
                let pick = self.draw(keywords.len() + PIECES.len());
                let piece = match keywords.get(pick) {
                    Some(keyword) => keyword.as_bytes(),
                    None => PIECES[pick - keywords.len()],
                };
                self.insert(piece);
            }
            Mutation::DigitsInsert => {
                let mut digits = [0u8; DIGITS_MAX as usize];
                let count = 1 + self.draw(DIGITS_MAX as usize);
                for digit in &mut digits[..count] {
                    *digit = b'0' + self.random.below(10) as u8;
                }
                self.insert(&digits[..count]);
            }
            Mutation::BitFlip | Mutation::ByteDelete | Mutation::ByteReplace => {}
        }
    }

    /// Inserts `piece` at a drawn position, unless the input would pass `INPUT_BYTES_MAX`.
    fn insert(&mut self, piece: &[u8]) {
        if self.input.len() + piece.len() > INPUT_BYTES_MAX {
            return;
        }
        let position = self.draw(self.input.len() + 1);
        self.input.splice(position..position, piece.iter().copied());
    }

    fn entry_draw(&mut self) -> Option<&'corpus [u8]> {
        if self.corpus.is_empty() {
            return None;
        }
        let corpus = self.corpus;
        Some(&corpus[self.draw(corpus.len())])
    }

    /// A byte, half the time printable ASCII, so most replacements stay near source.
    fn byte_draw(&mut self) -> u8 {
        let draw = self.random.next_u64();
        if draw & 1 == 0 { b' ' + ((draw >> 8) % 95) as u8 } else { (draw >> 8) as u8 }
    }

    fn draw(&mut self, bound: usize) -> usize {
        self.random.below(bound as u64) as usize
    }
}

/// Runs `target` over `run.inputs` mutations of the corpus, catching each panic, and each input past
/// `run.input_ns_limit` by `clock`, as a finding.
pub fn mutation_run(target: fn(&[u8]), run: &MutationRun, clock: &dyn Clock) -> MutationReport {
    let _span = harness::probe!("mutate", run.inputs);
    let mut mutator = Mutator::new(run.seed, &run.corpus);
    let mut report = MutationReport { inputs: 0, findings: Vec::new(), slowest_ns: 0 };
    while report.inputs < run.inputs {
        let count = (run.inputs - report.inputs).min(BATCH_INPUTS);
        let batch = Arc::new(mutator.batch(count as usize));
        batch_run(target, &batch, run.input_ns_limit, clock, &mut report);
        report.inputs += count;
    }
    harness::counter!("mutate.inputs", report.inputs);
    harness::counter!("mutate.findings", report.findings.len() as u64);
    harness::log!(Level::Info, "mutate.report", report.findings.len() as u64, report.slowest_ns);
    report
}

/// Runs one batch, a watched run after each hang going on from the input after it.
fn batch_run(target: fn(&[u8]), batch: &Arc<Batch>, limit_ns: u64, clock: &dyn Clock, report: &mut MutationReport) {
    let mut first = 0;
    loop {
        let inputs = batch.clone();
        let work = Arc::new(move |index: usize| target(inputs.input(index)));
        let watched = match watched_run(work, first, batch.count(), clock, limit_ns) {
            Ok(watched) => watched,
            Err(error) => panic!("the mutator's watched thread cannot start: {error}"),
        };
        report.slowest_ns = report.slowest_ns.max(watched.slowest_ns);
        for panic in watched.panics {
            report.findings.push(Finding { input: batch.input(panic.index).to_vec(), message: panic.message });
        }
        let Some(hang) = watched.hang else { return };
        report.findings.push(Finding {
            input: batch.input(hang.index).to_vec(),
            message: format!("the input ran {} ns, past the limit of {limit_ns} ns", hang.ns),
        });
        first = hang.index + 1;
    }
}

/// The four mutations of R-309's suite, each applied once to a valid program.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiagnosticMutationKind {
    /// A name renamed to one no declaration has.
    Rename,
    /// One token deleted.
    TokenDelete,
    /// Two arguments of one call swapped.
    ArgumentSwap,
    /// A type written in a declaration changed to another.
    TypeChange,
}

const _: () = assert!(size_of::<DiagnosticMutationKind>() == 1);

/// One case of R-309's one-mutation diagnostics suite: a valid program and the program one seeded mutation makes of it.
pub struct DiagnosticMutation {
    pub kind: DiagnosticMutationKind,
    /// The valid program, a whole file opening with its scope line; it checks without a diagnostic.
    pub original: Vec<u8>,
    /// `original` after the one mutation.
    pub mutated: Vec<u8>,
    /// The bytes of `mutated` the mutation wrote, `mutated_start..mutated_end`; a deleted token leaves the empty
    /// range where it stood.
    pub mutated_start: u32,
    pub mutated_end: u32,
    /// Whether R-141 gives the mutation a `certain` fix, a renamed name's closest name or a deleted `;`, which has only a
    /// `suggested` one where the next token stands on its line and is no `}`, R-309.
    pub fix_certain: bool,
    /// A rename's original name, which the diagnostic's candidates of R-140 should hold; `None` for the others.
    pub original_name: Option<String>,
}

/// The case of `seed`: a valid program drawn by the seed and one mutation of it, R-309.
pub fn diagnostic_mutation(_seed: Seed) -> DiagnosticMutation {
    harness::not_supported("P2")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus() -> Vec<Vec<u8>> {
        vec![b"scope main;\n\nconst main := fn() {};\n".to_vec(), b"let x := 0x1f;".to_vec(), Vec::new()]
    }

    #[test]
    fn mutator_gives_same_batch_for_same_seed() {
        let corpus = corpus();
        let first = Mutator::new(Seed(7), &corpus).batch(500);
        let second = Mutator::new(Seed(7), &corpus).batch(500);
        assert_eq!(first, second);
        let other = Mutator::new(Seed(8), &corpus).batch(500);
        assert_ne!(first, other);
    }

    #[test]
    fn mutator_keeps_inputs_within_length_limit() {
        let corpus = vec![vec![b'a'; INPUT_BYTES_MAX * 2]];
        let batch = Mutator::new(Seed(1), &corpus).batch(200);
        assert_eq!(batch.count(), 200);
        assert!((0..batch.count()).all(|index| batch.input(index).len() <= INPUT_BYTES_MAX));
    }

    #[test]
    fn mutator_changes_most_inputs() {
        let corpus = corpus();
        let batch = Mutator::new(Seed(3), &corpus).batch(1000);
        let unchanged = (0..batch.count()).filter(|&index| corpus.iter().any(|entry| entry == batch.input(index)));
        assert!(unchanged.count() < 100);
    }

    #[test]
    fn mutator_makes_inputs_from_empty_corpus() {
        let batch = Mutator::new(Seed(5), &[]).batch(100);
        assert!((0..batch.count()).any(|index| !batch.input(index).is_empty()));
    }

    #[test]
    fn mutator_inserts_keywords_and_comments() {
        let corpus = vec![Vec::new()];
        let batch = Mutator::new(Seed(11), &corpus).batch(5000);
        let contains = |needle: &[u8]| {
            (0..batch.count()).any(|index| batch.input(index).windows(needle.len()).any(|window| window == needle))
        };
        assert!(contains(b"scope"));
        assert!(contains(b"//"));
        assert!(contains(b"\""));
    }
}
