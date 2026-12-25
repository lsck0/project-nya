//! A graph of numbers and its knots, the sets whose members all lead to each other: what needs what among the
//! declarations, the parameters of types and the functions of a program.

use std::collections::BTreeMap;

/// What needs what, each by its number: the needs of number `i` are `needs[starts[i]..starts[i + 1]]`.
pub(crate) struct Graph {
    pub(crate) needs: Vec<u32>,
    pub(crate) starts: Vec<u32>,
}

impl Graph {
    pub(crate) fn needs_of(&self, index: u32) -> &[u32] {
        &self.needs[self.starts[index as usize] as usize..self.starts[index as usize + 1] as usize]
    }

    /// The sets of `members`, more than one or one that needs itself, whose every member needs every other through
    /// members alone: Tarjan's search, each need looked at once, on a stack of its own.
    pub(crate) fn knots(&self, members: &[u32]) -> Vec<Vec<u32>> {
        /// The order it was met in, 0 before, and the earliest met that it leads back to.
        #[derive(Clone, Copy)]
        struct Visit {
            met: u32,
            low: u32,
            is_open: bool,
        }
        let mut visits: BTreeMap<u32, Visit> =
            members.iter().map(|&member| (member, Visit { met: 0, low: 0, is_open: false })).collect();
        let (mut knots, mut open, mut count) = (Vec::new(), Vec::new(), 0);
        for &root in members {
            if visits[&root].met != 0 {
                continue;
            }
            // Each declaration on the way and how many of its needs were looked at.
            let mut way: Vec<(u32, usize)> = vec![(root, 0)];
            while let Some((at, looked)) = way.last_mut() {
                let at = *at;
                if *looked == 0 && visits[&at].met == 0 {
                    count += 1;
                    visits.insert(at, Visit { met: count, low: count, is_open: true });
                    open.push(at);
                }
                if let Some(&next) = self.needs_of(at).get(*looked) {
                    *looked += 1;
                    match visits.get(&next).copied() {
                        Some(Visit { met: 0, .. }) => way.push((next, 0)),
                        Some(Visit { met, is_open: true, .. }) => lower(&mut visits, at, met),
                        _ => {}
                    }
                    continue;
                }
                way.pop();
                let Visit { met, low, .. } = visits[&at];
                if let Some(&(before, _)) = way.last() {
                    lower(&mut visits, before, low);
                }
                if met == low {
                    let start = open.iter().rposition(|&member| member == at).unwrap_or(0);
                    let knot = open.split_off(start);
                    for member in &knot {
                        visits.entry(*member).and_modify(|visit| visit.is_open = false);
                    }
                    if knot.len() > 1 || self.needs_of(at).contains(&at) {
                        knots.push(knot);
                    }
                }
            }
        }
        fn lower(visits: &mut BTreeMap<u32, Visit>, at: u32, low: u32) {
            visits.entry(at).and_modify(|visit| visit.low = visit.low.min(low));
        }
        knots
    }
}
