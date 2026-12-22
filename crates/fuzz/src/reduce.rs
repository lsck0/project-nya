//! The reducer, COMPILER_SPEC, Fuzzing: shrinks a failing case's choice sequence, then its tree, and writes the
//! smallest failing case to `tests/regressions/` as a golden test.
//!
//! A candidate is kept only while it still fails, by the caller's predicate over the program's bytes, and only when it
//! is smaller by shortlex, shorter first, then lower element by element; so each pass ends at a fixpoint or at the
//! replay budget, and one input and one set of options give one result.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use harness::log::Level;
use harness::sim::{FileSystem, Seed};

/// Where the reduced cases live, relative to the repository's root.
pub const REGRESSIONS_DIRECTORY: &str = "tests/regressions";

pub struct ReduceOptions {
    /// The most candidates both passes together replay; the smallest failing case found so far is the result when
    /// they run out.
    pub replays_max: u32,
}

impl ReduceOptions {
    /// The rerun budget R-339 gives a shrinker by default.
    pub const STANDARD: Self = Self { replays_max: 10_000 };
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Reduction {
    /// The shrunk choice sequence, which replays to the program the tree pass started from; empty when no sequence
    /// pass ran, as from `tree_shrink`.
    pub choices: Vec<u32>,
    /// The smallest failing program, after both passes.
    pub program: Vec<u8>,
    /// The candidates replayed, the original's own replay not counted.
    pub replays: u32,
    /// Whether the budget ran out before both passes reached their fixpoint.
    pub exhausted: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReduceError {
    /// The replay rejects the original choice sequence, so there is no program to shrink.
    ReplayRejected,
    /// The original program does not fail, so there is no failure to keep.
    NotFailing,
}

impl fmt::Display for ReduceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            ReduceError::ReplayRejected => "the replay rejects the original choice sequence",
            ReduceError::NotFailing => "the original program does not fail",
        })
    }
}

impl std::error::Error for ReduceError {}

/// One edit of `Edits`: it replaces the program's bytes `start..end` with the pool's bytes up to `replacement_end`,
/// from the previous edit's `replacement_end`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct EditSpan {
    start: u32,
    end: u32,
    replacement_end: u32,
}

const _: () = assert!(size_of::<EditSpan>() == 12);

/// The edits a tree pass proposes over one program, flat: spans in the order tried, their replacements in one pool.
#[derive(Default, Debug)]
pub struct Edits {
    spans: Vec<EditSpan>,
    replacements: Vec<u8>,
}

impl Edits {
    /// Proposes replacing the program's bytes `start..end`, `start <= end`, with `replacement`.
    pub fn push(&mut self, start: u32, end: u32, replacement: &[u8]) {
        assert!(start <= end, "an edit's span {start}..{end} runs backwards");
        self.replacements.extend_from_slice(replacement);
        let replacement_end = u32::try_from(self.replacements.len());
        let replacement_end = replacement_end.unwrap_or_else(|_| panic!("the edits' replacements pass 4 GiB"));
        self.spans.push(EditSpan { start, end, replacement_end });
    }

    pub fn count(&self) -> usize {
        self.spans.len()
    }

    pub fn clear(&mut self) {
        self.spans.clear();
        self.replacements.clear();
    }

    /// Writes `program` with edit `index` applied into `output`.
    fn apply(&self, index: usize, program: &[u8], output: &mut Vec<u8>) {
        let span = self.spans[index];
        let replacement_start = index.checked_sub(1).map_or(0, |previous| self.spans[previous].replacement_end);
        let (start, end) = (span.start as usize, span.end as usize);
        assert!(end <= program.len(), "the edit {start}..{end} passes the program's {} bytes", program.len());
        output.clear();
        output.extend_from_slice(&program[..start]);
        output.extend_from_slice(&self.replacements[replacement_start as usize..span.replacement_end as usize]);
        output.extend_from_slice(&program[end..]);
    }
}

/// Whether `candidate` comes before `current` in shortlex order.
fn shortlex_less<Element: Ord>(candidate: &[Element], current: &[Element]) -> bool {
    candidate.len() < current.len() || (candidate.len() == current.len() && candidate < current)
}

/// The budget ran out: the passes stop and the smallest failing case found is the result.
struct Exhausted;

struct Budget {
    replays: u32,
    replays_max: u32,
}

impl Budget {
    fn spend(&mut self) -> Result<(), Exhausted> {
        if self.replays >= self.replays_max {
            return Err(Exhausted);
        }
        self.replays += 1;
        Ok(())
    }
}

/// The sequence pass: the smallest failing sequence so far, its program, and the candidate being built.
struct ChoiceSearch<'run, Replay, Fails> {
    replay: &'run mut Replay,
    fails: &'run mut Fails,
    budget: &'run mut Budget,
    choices: Vec<u32>,
    program: Vec<u8>,
    candidate: Vec<u32>,
}

impl<Replay, Fails> ChoiceSearch<'_, Replay, Fails>
where
    Replay: FnMut(&[u32]) -> Option<Vec<u8>>,
    Fails: FnMut(&[u8]) -> bool,
{
    /// Deletes chunks at halving sizes and lowers values toward 0 until a round changes nothing.
    fn fixpoint_run(&mut self) -> Result<(), Exhausted> {
        loop {
            let deleted = self.chunks_delete()?;
            let lowered = self.values_lower()?;
            if !deleted && !lowered {
                return Ok(());
            }
        }
    }

    /// Replays `self.candidate`, a sequence before `self.choices` in shortlex order, and keeps it when its program
    /// still fails.
    fn candidate_keep(&mut self) -> Result<bool, Exhausted> {
        debug_assert!(shortlex_less(&self.candidate, &self.choices));
        self.budget.spend()?;
        let Some(program) = (self.replay)(&self.candidate) else { return Ok(false) };
        if !(self.fails)(&program) {
            return Ok(false);
        }
        std::mem::swap(&mut self.choices, &mut self.candidate);
        self.program = program;
        Ok(true)
    }

    /// Deletes each chunk of the largest power of two the sequence holds, then of half that, down to single choices,
    /// the next chunk starting where a kept deletion was.
    fn chunks_delete(&mut self) -> Result<bool, Exhausted> {
        let mut changed = false;
        let mut size = self.choices.len().checked_ilog2().map_or(0, |power| 1 << power);
        while size > 0 {
            let mut start = 0;
            while start < self.choices.len() {
                let end = (start + size).min(self.choices.len());
                self.candidate.clear();
                self.candidate.extend_from_slice(&self.choices[..start]);
                self.candidate.extend_from_slice(&self.choices[end..]);
                if self.candidate_keep()? {
                    changed = true;
                } else {
                    start = end;
                }
            }
            size /= 2;
        }
        Ok(changed)
    }

    /// Lowers each choice to 0, else to a lower failing value a binary search between 0 and it finds, the lowest
    /// one when failing is monotone in that choice.
    fn values_lower(&mut self) -> Result<bool, Exhausted> {
        let mut changed = false;
        for index in 0..self.choices.len() {
            let value = self.choices[index];
            if value == 0 {
                continue;
            }
            if self.value_keep(index, 0)? {
                changed = true;
                continue;
            }
            let (mut passing, mut failing) = (0, value);
            while failing - passing > 1 {
                let middle = passing + (failing - passing) / 2;
                if self.value_keep(index, middle)? {
                    failing = middle;
                    changed = true;
                } else {
                    passing = middle;
                }
            }
        }
        Ok(changed)
    }

    fn value_keep(&mut self, index: usize, value: u32) -> Result<bool, Exhausted> {
        self.candidate.clear();
        self.candidate.extend_from_slice(&self.choices);
        self.candidate[index] = value;
        self.candidate_keep()
    }
}

/// The tree pass: the smallest failing program so far and the candidate being built.
struct TreeSearch<'run, Propose, Fails> {
    propose: &'run mut Propose,
    fails: &'run mut Fails,
    budget: &'run mut Budget,
    program: Vec<u8>,
    candidate: Vec<u8>,
    edits: Edits,
}

impl<Propose, Fails> TreeSearch<'_, Propose, Fails>
where
    Propose: FnMut(&[u8], &mut Edits),
    Fails: FnMut(&[u8]) -> bool,
{
    /// Tries the proposed edits in order; the first kept starts a new proposal over the smaller program, and a
    /// proposal none of whose edits is kept is the fixpoint.
    fn fixpoint_run(&mut self) -> Result<(), Exhausted> {
        'proposal: loop {
            self.edits.clear();
            (self.propose)(&self.program, &mut self.edits);
            for index in 0..self.edits.count() {
                self.edits.apply(index, &self.program, &mut self.candidate);
                if !shortlex_less(&self.candidate, &self.program) {
                    continue;
                }
                self.budget.spend()?;
                if (self.fails)(&self.candidate) {
                    std::mem::swap(&mut self.program, &mut self.candidate);
                    continue 'proposal;
                }
            }
            return Ok(());
        }
    }
}

/// Shrinks a failing choice sequence: `replay` turns a sequence into a program, `None` when it rejects it, and `fails`
/// says whether a program shows the failure.
pub fn choices_shrink(
    choices: &[u32],
    replay: impl FnMut(&[u32]) -> Option<Vec<u8>>,
    fails: impl FnMut(&[u8]) -> bool,
    options: &ReduceOptions,
) -> Result<Reduction, ReduceError> {
    case_reduce(choices, replay, fails, |_: &[u8], _: &mut Edits| {}, options)
}

/// Shrinks a failing program's tree: `propose` writes the edits that shrink one program's tree into `edits`, in the
/// order to try them, and `fails` says whether a program shows the failure.
pub fn tree_shrink(
    program: &[u8],
    mut propose: impl FnMut(&[u8], &mut Edits),
    mut fails: impl FnMut(&[u8]) -> bool,
    options: &ReduceOptions,
) -> Result<Reduction, ReduceError> {
    if !fails(program) {
        return Err(ReduceError::NotFailing);
    }
    let mut budget = Budget { replays: 0, replays_max: options.replays_max };
    let (program, exhausted) = tree_pass(program.to_vec(), &mut propose, &mut fails, &mut budget);
    Ok(reduction_report(Reduction { choices: Vec::new(), program, replays: budget.replays, exhausted }))
}

/// Shrinks a failing case's choice sequence, then its program's tree, both passes within one budget; the tree pass
/// does not run when the sequence pass spent it all.
pub fn case_reduce(
    choices: &[u32],
    mut replay: impl FnMut(&[u32]) -> Option<Vec<u8>>,
    mut fails: impl FnMut(&[u8]) -> bool,
    mut propose: impl FnMut(&[u8], &mut Edits),
    options: &ReduceOptions,
) -> Result<Reduction, ReduceError> {
    let _span = harness::probe!("reduce", choices.len() as u64);
    let program = replay(choices).ok_or(ReduceError::ReplayRejected)?;
    if !fails(&program) {
        return Err(ReduceError::NotFailing);
    }
    let mut budget = Budget { replays: 0, replays_max: options.replays_max };
    let mut choice_search = ChoiceSearch {
        replay: &mut replay,
        fails: &mut fails,
        budget: &mut budget,
        choices: choices.to_vec(),
        program,
        candidate: Vec::with_capacity(choices.len()),
    };
    let choices_exhausted = choice_search.fixpoint_run().is_err();
    let choices = std::mem::take(&mut choice_search.choices);
    let program = std::mem::take(&mut choice_search.program);
    let (program, exhausted) =
        if choices_exhausted { (program, true) } else { tree_pass(program, &mut propose, &mut fails, &mut budget) };
    Ok(reduction_report(Reduction { choices, program, replays: budget.replays, exhausted }))
}

/// Runs the tree pass over a failing `program` to its fixpoint or the budget's end: the smallest failing program
/// found, and whether the budget ran out.
fn tree_pass(
    program: Vec<u8>,
    propose: &mut impl FnMut(&[u8], &mut Edits),
    fails: &mut impl FnMut(&[u8]) -> bool,
    budget: &mut Budget,
) -> (Vec<u8>, bool) {
    let _span = harness::probe!("reduce.tree", program.len() as u64);
    let mut search = TreeSearch {
        propose,
        fails,
        budget,
        candidate: Vec::with_capacity(program.len()),
        program,
        edits: Edits::default(),
    };
    let exhausted = search.fixpoint_run().is_err();
    (search.program, exhausted)
}

fn reduction_report(reduction: Reduction) -> Reduction {
    harness::counter!("reduce.replays", u64::from(reduction.replays));
    harness::counter!("reduce.choices", reduction.choices.len() as u64);
    harness::counter!("reduce.bytes", reduction.program.len() as u64);
    harness::log!(Level::Info, "reduce.report", u64::from(reduction.replays), u64::from(reduction.exhausted));
    reduction
}

/// The two files of one reduced case: the program, `<seed>.nl`, and its expected output beside it, `<seed>.expected`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RegressionPaths {
    pub program: PathBuf,
    pub expected: PathBuf,
}

impl RegressionPaths {
    /// The paths of the case of `seed`, its decimal value naming both files, under `directory`.
    pub fn new(directory: &Path, seed: Seed) -> Self {
        Self {
            program: directory.join(format!("{}.nl", seed.0)),
            expected: directory.join(format!("{}.expected", seed.0)),
        }
    }
}

/// Writes a reduced case of `seed` under `directory`, `REGRESSIONS_DIRECTORY` from the repository's root: `program`,
/// and `expected`, the output the oracle gives for it, as the golden it is checked against. The program is written
/// last, so a failed write never leaves a `<seed>.nl` without its expected output.
pub fn regression_write(
    files: &dyn FileSystem,
    directory: &Path,
    seed: Seed,
    program: &[u8],
    expected: &[u8],
) -> io::Result<RegressionPaths> {
    let _span = harness::probe!("reduce.write", seed.0);
    let paths = RegressionPaths::new(directory, seed);
    files.write(&paths.expected, expected)?;
    files.write(&paths.program, program)?;
    harness::log!(Level::Info, "reduce.write", seed.0, program.len() as u64);
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_apply_each_span_with_its_own_replacement() {
        let mut edits = Edits::default();
        edits.push(0, 2, b"");
        edits.push(1, 3, b"xyz");
        edits.push(4, 4, b"!");
        let mut output = Vec::new();
        edits.apply(0, b"abcd", &mut output);
        assert_eq!(output, b"cd");
        edits.apply(1, b"abcd", &mut output);
        assert_eq!(output, b"axyzd");
        edits.apply(2, b"abcd", &mut output);
        assert_eq!(output, b"abcd!");
        edits.clear();
        assert_eq!(edits.count(), 0);
    }

    #[test]
    #[should_panic(expected = "passes the program's")]
    fn edits_apply_refuses_span_past_program() {
        let mut edits = Edits::default();
        edits.push(2, 9, b"");
        edits.apply(0, b"abc", &mut Vec::new());
    }

    #[test]
    fn shortlex_orders_shorter_first_then_lower() {
        assert!(shortlex_less(&[9], &[0, 0]));
        assert!(shortlex_less(&[1, 2], &[1, 3]));
        assert!(!shortlex_less(&[1, 3], &[1, 3]));
        assert!(!shortlex_less(&[0, 0], &[9]));
    }

    #[test]
    fn budget_spends_up_to_its_maximum() {
        let mut budget = Budget { replays: 0, replays_max: 2 };
        assert!(budget.spend().is_ok());
        assert!(budget.spend().is_ok());
        assert!(budget.spend().is_err());
        assert_eq!(budget.replays, 2);
    }
}
