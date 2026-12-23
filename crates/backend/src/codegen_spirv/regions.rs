//! The regions of one shader function, R-090: which blocks each `if`, `switch`, `loop`, labelled block and `defer` of
//! the checked tree covers, one SPIR-V construct each. The lowering writes them beside the function's IR, which stays
//! the CFG LLVM reads, so no structurizer guesses them back.

use crate::ir::opcode::Opcode;
use crate::ir::{Block, IrFunction};

/// No block: of a region nothing follows, and of a loop whose edges back name its first block alone.
pub const BLOCK_NONE: u32 = u32::MAX;
/// The function's own level, around every region.
pub(super) const NODE_NONE: u32 = u32::MAX;
/// The deepest nesting of regions a shader has; the emitter recurses once per level.
pub const REGION_DEPTH_MAX: usize = 200;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum RegionKind {
    /// Its first block ends in the `branch`, which stands in the region around it.
    If,
    /// Its first block ends in the `switch`, which stands in the region around it.
    Switch,
    Loop,
    /// A labelled block, a `defer`'s scope, an inlined `?` chain: anything left early that is no loop.
    Block,
}

/// One region: the blocks `start..end`, and the block after them that every normal exit enters, which is `end` itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Region {
    pub kind: RegionKind,
    pub start: u32,
    pub end: u32,
    /// `end`, or `BLOCK_NONE` when no path leaves the region normally.
    pub merge: u32,
    /// A loop's block that a `continue` enters and that jumps back to `start`, or `BLOCK_NONE`.
    pub again: u32,
}

const _: () = assert!(size_of::<Region>() == 20);

#[derive(Clone, Copy, Debug)]
pub(super) struct Node {
    pub region: Region,
    pub parent: u32,
    /// The first block inside: `start`, but for an `if` or a `switch` the one after it.
    pub content: u32,
    /// The end of what the emitter writes in order: a loop's `again` block where that is its SPIR-V continue block.
    pub content_end: u32,
    /// Whether SPIR-V lets a nested block branch straight to its merge: all but an `if` written as a plain selection.
    pub breakable: bool,
}

const _: () = assert!(size_of::<Node>() == 36);

/// Where an edge goes, seen from the region it leaves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Target {
    /// A block of the same level, entered once.
    Inside(u32),
    Break(u32),
    Continue(u32),
}

#[derive(Debug, Default)]
pub(super) struct Tree {
    /// Outer before inner.
    pub nodes: Vec<Node>,
    /// The innermost node each block lies in.
    pub of_block: Vec<u32>,
}

fn is_selection(kind: RegionKind) -> bool {
    matches!(kind, RegionKind::If | RegionKind::Switch)
}

fn content_of(region: &Region) -> u32 {
    region.start + u32::from(is_selection(region.kind))
}

impl Tree {
    /// The tree of `regions`, each listed after the ones around it. `is_plain` says whether a block's instructions can
    /// stand in a SPIR-V continue block, where nothing traps and nothing returns.
    pub fn new(function: &IrFunction, regions: &[Region], is_plain: impl Fn(&Block) -> bool) -> Result<Self, String> {
        let mut tree = Self::nested(function, regions)?;
        let mut wrapped: Vec<Region> = Vec::new();
        for index in 0..tree.nodes.len() {
            let node = tree.nodes[index];
            let again = node.region.again;
            if node.region.kind != RegionKind::Loop || again == BLOCK_NONE {
                continue;
            }
            if again <= node.region.start || again >= node.region.end {
                return Err(format!(
                    "the loop at block {} names no block of its own to continue in",
                    node.region.start
                ));
            }
            let block = &function.blocks[again as usize];
            let jumps_back = terminator_of(function, again)
                .is_some_and(|(opcode, edges)| opcode == Opcode::Jump && edges == [node.region.start]);
            if again + 1 == node.region.end
                && jumps_back
                && tree.of_block[again as usize] == index as u32
                && is_plain(block)
            {
                tree.nodes[index].content_end = again;
            } else if !tree.is_entered_once(function, again, index as u32) {
                let body = Region {
                    kind: RegionKind::Block,
                    start: node.region.start,
                    end: again,
                    merge: again,
                    again: BLOCK_NONE,
                };
                wrapped.push(body);
            }
        }
        if !wrapped.is_empty() {
            let inline: Vec<Region> =
                tree.nodes.iter().filter(|node| node.content_end != node.region.end).map(|node| node.region).collect();
            let mut all: Vec<Region> = Vec::new();
            for region in regions {
                all.push(*region);
                if region.kind == RegionKind::Loop {
                    all.extend(wrapped.iter().filter(|body| body.start == region.start && body.end == region.again));
                }
            }
            tree = Self::nested(function, &all)?;
            for node in &mut tree.nodes {
                if inline.contains(&node.region) {
                    node.content_end = node.region.again;
                }
            }
        }
        tree.breakable_mark(function)?;
        Ok(tree)
    }

    fn nested(function: &IrFunction, regions: &[Region]) -> Result<Self, String> {
        let block_count = function.blocks.len() as u32;
        let mut ordered = regions.to_vec();
        ordered.sort_by_key(|region| (content_of(region), std::cmp::Reverse(region.end)));
        let mut tree =
            Self { nodes: Vec::with_capacity(ordered.len()), of_block: vec![NODE_NONE; function.blocks.len()] };
        let mut open: Vec<u32> = Vec::new();
        for region in ordered {
            let content = content_of(&region);
            let named = |rule: &str| format!("the region of blocks {}..{} {rule}", region.start, region.end);
            if region.end > block_count || content > region.end || region.start >= region.end {
                return Err(named("lies outside the function"));
            }
            if region.merge != BLOCK_NONE && (region.merge != region.end || region.end >= block_count) {
                return Err(named("is followed by another block than its last one's next"));
            }
            let expected = match region.kind {
                RegionKind::If => Some(Opcode::Branch),
                RegionKind::Switch => Some(Opcode::Switch),
                RegionKind::Loop | RegionKind::Block => None,
            };
            let opcode = terminator_of(function, region.start).map(|(opcode, _)| opcode);
            if expected.is_some() && opcode != expected {
                return Err(named("starts in a block that ends in no such choice"));
            }
            while open.last().is_some_and(|node| tree.nodes[*node as usize].region.end <= region.start) {
                open.pop();
            }
            let parent = open.last().copied().unwrap_or(NODE_NONE);
            if parent != NODE_NONE {
                let around = &tree.nodes[parent as usize];
                if region.start < around.content || region.end > around.region.end {
                    return Err(named("crosses the end of the one around it"));
                }
            }
            if open.len() >= REGION_DEPTH_MAX {
                return Err(format!("regions nest deeper than {REGION_DEPTH_MAX}"));
            }
            let index = tree.nodes.len() as u32;
            tree.of_block[content as usize..region.end as usize].fill(index);
            tree.nodes.push(Node {
                region,
                parent,
                content,
                content_end: region.end,
                breakable: region.kind != RegionKind::If,
            });
            open.push(index);
        }
        Ok(tree)
    }

    pub fn encloses(&self, outer: u32, inner: u32) -> bool {
        let mut node = inner;
        while node != outer {
            if node == NODE_NONE {
                return false;
            }
            node = self.nodes[node as usize].parent;
        }
        true
    }

    /// The region whose first block `block` is, directly inside `parent`: a choice it ends in, or a body it begins.
    pub fn child(&self, parent: u32, block: u32, selection: bool) -> Option<u32> {
        let found = self.nodes.iter().position(|node| {
            node.parent == parent && node.region.start == block && is_selection(node.region.kind) == selection
        });
        found.map(|index| index as u32)
    }

    /// Where the edge to `block` goes from inside `context`.
    pub fn target(&self, context: u32, block: u32) -> Result<Target, String> {
        let mut node = context;
        while node != NODE_NONE {
            let around = &self.nodes[node as usize];
            if around.region.merge == block {
                return Ok(Target::Break(node));
            }
            let goes_on = block == around.region.start || (block == around.content_end && block < around.region.end);
            if around.region.kind == RegionKind::Loop && goes_on {
                return Ok(Target::Continue(node));
            }
            node = around.parent;
        }
        // The block's own level, or the level around every region that begins with it.
        let mut level = self.of_block.get(block as usize).copied().unwrap_or(NODE_NONE);
        while level != context && level != NODE_NONE {
            let around = &self.nodes[level as usize];
            if around.region.start != block || is_selection(around.region.kind) {
                break;
            }
            level = around.parent;
        }
        if level == context {
            Ok(Target::Inside(block))
        } else {
            Err(format!("an edge enters block {block} past the start of its region"))
        }
    }

    /// The region the edges of `block`'s terminator leave from: the choice it opens, else the one it lies in.
    pub fn edge_context(&self, block: u32) -> u32 {
        let own = self.of_block[block as usize];
        self.child(own, block, true).unwrap_or(own)
    }

    fn is_entered_once(&self, function: &IrFunction, block: u32, level: u32) -> bool {
        let mut entries = 0;
        let mut all_plain = true;
        for source in 0..function.blocks.len() as u32 {
            let Some((opcode, edges)) = terminator_of(function, source) else { continue };
            let count = edges.iter().filter(|edge| **edge == block).count();
            entries += count;
            all_plain &= count == 0 || (opcode == Opcode::Jump && self.of_block[source as usize] == level);
        }
        entries == 1 && all_plain
    }

    /// An `if` whose merge a nested or conditional edge enters is written as a switch, whose merge SPIR-V lets those
    /// edges enter.
    fn breakable_mark(&mut self, function: &IrFunction) -> Result<(), String> {
        for block in 0..function.blocks.len() as u32 {
            let Some((opcode, edges)) = terminator_of(function, block) else { continue };
            let context = self.edge_context(block);
            let is_choice = context != self.of_block[block as usize];
            for edge in edges {
                if let Target::Break(node) = self.target(context, edge)?
                    && (node != context || (opcode != Opcode::Jump && !is_choice))
                {
                    self.nodes[node as usize].breakable = true;
                }
            }
        }
        Ok(())
    }
}

/// A block's last instruction: its opcode and the blocks it enters.
fn terminator_of(function: &IrFunction, block: u32) -> Option<(Opcode, Vec<u32>)> {
    let block = function.blocks.get(block as usize)?;
    let last = function.instruction((block.instructions_start + block.instruction_count).checked_sub(1)?)?;
    Some((last.opcode, function.edges(last)?.iter().map(|edge| edge.block).collect()))
}
