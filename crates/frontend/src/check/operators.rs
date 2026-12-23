//! The program's operator and conversion declarations, R-044, R-269, indexed for the choice of an operator use.

use std::hash::{Hash as _, Hasher as _};

use super::{Db, SignatureKind, Type, View, program_files};
use crate::database::{self as queries, Declaration, DeclarationKind, SourceFile, name_text};
use crate::syntax::{NodeIndex, NodeKind};

/// How a precedence group's chain of one operator folds, R-269: from the left by default, from the right, or not at
/// all, so a second operator of the group is an error.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Associativity {
    Left,
    Right,
    None,
}

/// The group a symbol's operators join, R-269.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SymbolGroup {
    /// No operator declaration has the symbol.
    Undeclared,
    /// Its declarations name no group, or one the precedence item does not hold.
    Ungrouped,
    Grouped(Associativity),
}

/// An operator declaration of the program, `T.(_ + _)` or `T.(_)`, for the checker's overload choice: its symbol and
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

/// Every operator declaration of the program, in file and source order, and two indexes: by key, a binary
/// operator's symbol and operand types, a conversion's target and source, so the checker finds an operator use's
/// candidates by binary search, and by symbol, its group's associativity.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Operators {
    pub entries: Vec<OperatorEntry>,
    /// The symbols, one after another.
    text: String,
    /// The parameter types, one list after another.
    types: Vec<Type>,
    /// Each entry's key hash and index, sorted, so the entries of one key come in file and source order.
    keys: Vec<(u64, u32)>,
    /// Each symbol once, a range of `text`, with its group, sorted by symbol.
    symbols: Vec<([u32; 2], SymbolGroup)>,
}

/// The operators of a key: the first in file and source order and how many there are.
#[derive(Clone, Copy, Debug)]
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

    /// The operators of `symbol` over the types `operand_types` gives, in file and source order.
    fn of_key(&self, symbol: &str, operands: (Type, Type)) -> impl Iterator<Item = &OperatorEntry> {
        let key = operator_key(symbol, operands.0, operands.1);
        let start = self.keys.partition_point(|&(hash, _)| hash < key);
        let run = self.keys[start..].iter().take_while(move |&&(hash, _)| hash == key);
        run.map(|&(_, index)| &self.entries[index as usize])
            .filter(move |entry| self.symbol(entry) == symbol && self.key(entry) == operands)
    }

    /// The operators and conversions of `file` no use tells from one declared there with the symbol, the owner and the
    /// types given, itself among them, R-186, in source order.
    pub fn alike<'operators>(
        &'operators self,
        db: Db<'operators>,
        file: SourceFile,
        symbol: &str,
        owner: Type,
        parameters: &[Type],
        result: Type,
    ) -> impl Iterator<Item = &'operators OperatorEntry> {
        self.of_key(symbol, operand_types(owner, parameters)).filter(move |entry| {
            (entry.owner, entry.result, self.parameters(entry)) == (owner, result, parameters)
                && entry.declaration.file(db) == file
        })
    }

    /// The operators `symbol` over `left` and `right`, or with an empty symbol the conversions into `left` from
    /// `right`; a duplicate counts with the first, since its own error is the only one, R-186.
    pub fn find(&self, db: Db<'_>, symbol: &str, left: Type, right: Type) -> OperatorMatches {
        let mut matches = OperatorMatches { first: None, count: 0 };
        for entry in self.of_key(symbol, (left, right)) {
            let file = entry.declaration.file(db);
            let mut alike = self.alike(db, file, symbol, entry.owner, self.parameters(entry), entry.result);
            if alike.next().is_some_and(|first| first.declaration != entry.declaration) {
                continue;
            }
            matches.count += 1;
            matches.first = matches.first.or(Some(*entry));
        }
        matches
    }

    /// The group of `symbol`'s operators.
    pub fn group(&self, symbol: &str) -> SymbolGroup {
        let text = |range: [u32; 2]| &self.text[range[0] as usize..range[1] as usize];
        match self.symbols.binary_search_by(|&(range, _)| text(range).cmp(symbol)) {
            Ok(index) => self.symbols[index].1,
            Err(_) => SymbolGroup::Undeclared,
        }
    }
}

/// Each group's name and associativity, from the precedence item's literal, R-269: `.name = .{ ..., associativity =
/// .none }`, `.left` without one. The checker reads only the associativity of a chain of one operator; the graph
/// between groups is the syntax pass's fold.
fn precedence_groups(db: Db<'_>) -> Vec<(String, Associativity)> {
    let mut groups = Vec::new();
    let Some(item) = queries::language_items(db).first("precedence") else { return groups };
    let Some(syntax) = queries::declaration_syntax(db, item) else { return groups };
    let view = View::new(&syntax);
    let value = view.declaration().and_then(|node| view.slot(node, 2));
    let Some(call) = value.filter(|&value| view.kind(value) == NodeKind::Call) else { return groups };
    let arguments = view.slot(call, 1).map(|list| view.children(list)).unwrap_or_default();
    let [literal] = arguments.as_slice() else { return groups };
    for (name, group) in literal_pairs(&view, *literal) {
        let Some(name) = view.enum_name(name) else { continue };
        let mut associativity = Associativity::Left;
        for (key, value) in literal_pairs(&view, group) {
            if view.kind(key) == NodeKind::Identifier && view.token_text(key) == "associativity" {
                associativity = match view.enum_name(value) {
                    Some("right") => Associativity::Right,
                    Some("none") => Associativity::None,
                    _ => Associativity::Left,
                };
            }
        }
        groups.push((name.to_owned(), associativity));
    }
    groups
}

/// The `key = value` items of a literal `.{ ... }`, each a key node and a value node.
fn literal_pairs(view: &View<'_>, literal: NodeIndex) -> Vec<(NodeIndex, NodeIndex)> {
    if view.kind(literal) != NodeKind::Literal {
        return Vec::new();
    }
    let items = view.slot(literal, 1).map(|list| view.children(list)).unwrap_or_default();
    items
        .into_iter()
        .filter_map(|item| match view.children(item).as_slice() {
            [key, operator, value] if view.kind(item) == NodeKind::Chain && view.token_text(*operator) == "=" => {
                Some((*key, *value))
            }
            _ => None,
        })
        .collect()
}

/// Every operator declaration of the program, in file and source order, with each symbol's group.
pub(crate) fn operators_build(db: Db<'_>) -> Operators {
    let groups = precedence_groups(db);
    let mut operators = Operators::default();
    let mut symbol_groups: Vec<(String, SymbolGroup)> = Vec::new();
    for &file in program_files(db) {
        let names = queries::scope_declarations(db, file);
        for entry in &names.entries {
            if entry.kind != DeclarationKind::Function || entry.name[0] != entry.name[1] {
                continue;
            }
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
            if symbol.is_empty() {
                continue;
            }
            let associativity = operator
                .group
                .and_then(|group| groups.iter().find(|(name, _)| name == name_text(db, group)))
                .map(|&(_, associativity)| associativity);
            let group = associativity.map_or(SymbolGroup::Ungrouped, SymbolGroup::Grouped);
            match symbol_groups.iter_mut().find(|(known, _)| known == symbol) {
                // A further overload keeps the symbol's group, R-269, and a symbol in a second group is P1b's error.
                Some((_, known)) => {
                    if *known == SymbolGroup::Ungrouped {
                        *known = group;
                    }
                }
                None => symbol_groups.push((symbol.to_owned(), group)),
            }
        }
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
    symbol_groups.sort_by(|left, right| left.0.cmp(&right.0));
    for (symbol, group) in symbol_groups {
        let start = operators.text.len() as u32;
        operators.text.push_str(&symbol);
        operators.symbols.push(([start, operators.text.len() as u32], group));
    }
    operators
}
