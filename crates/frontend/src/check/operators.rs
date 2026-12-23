//! A file's operator and conversion declarations, R-044, R-269, indexed for the choice of an operator use.

use std::hash::{Hash as _, Hasher as _};

use super::{Db, SignatureKind, Type};
use crate::database::{self as queries, Declaration, DeclarationKind, NameEntry, SourceFile, name_text};

/// An operator declaration of a file, `T.(_ + _)` or `T.(_)`, for the checker's overload choice: its symbol and
/// parameter types as ranges of `Operators::text` and `Operators::types`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OperatorEntry {
    pub declaration: Declaration,
    pub owner: Type,
    pub result: Type,
    symbol: [u32; 2],
    parameters: [u32; 2],
}
const _: () = assert!(size_of::<OperatorEntry>() == 28);

/// Every operator declaration of one file, in source order, and an index by key, a binary operator's symbol and operand
/// types, a conversion's target and source, so the checker finds an operator use's candidates by binary search.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Operators {
    pub entries: Vec<OperatorEntry>,
    /// The symbols, one after another.
    text: String,
    /// The parameter types, one list after another.
    types: Vec<Type>,
    /// Each entry's key hash and index, sorted, so the entries of one key come in source order.
    keys: Vec<(u64, u32)>,
}

/// The operators of a key: the first found and how many there are.
#[derive(Clone, Copy, Debug, Default)]
pub struct OperatorMatches {
    pub first: Option<OperatorEntry>,
    pub count: usize,
}

/// The hash of an operator's key; a conversion's symbol is empty, its operands its target and source.
fn operator_key(symbol: &str, first: Type, second: Type) -> u64 {
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    (symbol, first, second).hash(&mut hasher);
    hasher.finish()
}

/// The types an operator is found by: `(left, right)` for a binary operator, `(target, source)` for a conversion.
fn operand_types(owner: Type, parameters: &[Type]) -> (Type, Type) {
    match parameters {
        [source] => (owner, *source),
        [left, right] => (*left, *right),
        _ => (Type::ERROR, Type::ERROR),
    }
}

impl Operators {
    pub fn symbol(&self, entry: &OperatorEntry) -> &str {
        &self.text[entry.symbol[0] as usize..entry.symbol[1] as usize]
    }

    pub fn parameters(&self, entry: &OperatorEntry) -> &[Type] {
        &self.types[entry.parameters[0] as usize..entry.parameters[1] as usize]
    }

    fn key(&self, entry: &OperatorEntry) -> (Type, Type) {
        operand_types(entry.owner, self.parameters(entry))
    }

    /// The operators of `symbol` over the types `operand_types` gives, in source order.
    fn of_key(&self, symbol: &str, operands: (Type, Type)) -> impl Iterator<Item = &OperatorEntry> {
        let key = operator_key(symbol, operands.0, operands.1);
        let start = self.keys.partition_point(|&(hash, _)| hash < key);
        let run = self.keys[start..].iter().take_while(move |&&(hash, _)| hash == key);
        run.map(|&(_, index)| &self.entries[index as usize])
            .filter(move |entry| self.symbol(entry) == symbol && self.key(entry) == operands)
    }

    /// The operators and conversions of the file no use tells from one declared there with the symbol, the owner and
    /// the types given, itself among them, R-186, in source order.
    pub fn alike(
        &self,
        symbol: &str,
        owner: Type,
        parameters: &[Type],
        result: Type,
    ) -> impl Iterator<Item = &OperatorEntry> {
        self.of_key(symbol, operand_types(owner, parameters))
            .filter(move |entry| (entry.owner, entry.result, self.parameters(entry)) == (owner, result, parameters))
    }

    /// The operators `symbol` over `left` and `right`, or with an empty symbol the conversions into `left` from
    /// `right`; a duplicate counts with the first, since its own error is the only one, R-186.
    pub fn find(&self, symbol: &str, left: Type, right: Type) -> OperatorMatches {
        let mut matches = OperatorMatches { first: None, count: 0 };
        for entry in self.of_key(symbol, (left, right)) {
            let mut alike = self.alike(symbol, entry.owner, self.parameters(entry), entry.result);
            if alike.next().is_some_and(|first| first.declaration != entry.declaration) {
                continue;
            }
            matches.count += 1;
            matches.first = matches.first.or(Some(*entry));
        }
        matches
    }
}

/// Every operator declaration of a file, in source order.
pub(crate) fn operators_build(db: Db<'_>, file: SourceFile) -> Operators {
    let mut operators = Operators::default();
    let names = queries::scope_declarations(db, file);
    // A function without a name is an operator, whose name is its pattern.
    let unnamed = |entry: &&NameEntry| entry.kind == DeclarationKind::Function && entry.name[0] == entry.name[1];
    for entry in names.entries.iter().filter(unnamed) {
        let signature = queries::declaration_signature(db, entry.declaration);
        let SignatureKind::Operator(operator) = &signature.kind else { continue };
        let symbol = name_text(db, operator.operator);
        let symbol_start = operators.text.len() as u32;
        operators.text.push_str(symbol);
        let parameters_start = operators.types.len() as u32;
        operators.types.extend_from_slice(&operator.function.parameters);
        operators.entries.push(OperatorEntry {
            declaration: entry.declaration,
            owner: operator.owner,
            result: operator.function.result,
            symbol: [symbol_start, operators.text.len() as u32],
            parameters: [parameters_start, operators.types.len() as u32],
        });
    }
    let mut keys: Vec<(u64, u32)> = operators
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let (first, second) = operators.key(entry);
            (operator_key(operators.symbol(entry), first, second), index as u32)
        })
        .collect();
    keys.sort_unstable();
    operators.keys = keys;
    operators
}
