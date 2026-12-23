//! `crates/backend/src/codegen_spirv/regions.rs`: generated regions make constructs every reader takes, R-094, and a
//! table that does not nest over the blocks is refused.

use backend::codegen_spirv::{BLOCK_NONE, REGION_DEPTH_MAX, Region, RegionKind, Stage};
use backend::ir::opcode::{Opcode, TrapKind};
use backend::ir::{Class, Type};
use harness::sim::{Random, SeededTest, seeded_run};

use fuzz::generate_shader::{DEPTH_MAX, U32, shader_random};

use super::body::{Draft, PLAIN, readers_take, refusal};

/// Each generated shader is five processes of the readers.
const READ_SHADERS: SeededTest = SeededTest {
    target: "backend",
    name: "codegen_spirv::regions::generated_shaders_pass_every_reader",
    seeds_full: 60,
};

#[test]
fn generated_shaders_pass_every_reader() {
    seeded_run(&READ_SHADERS, |seed| {
        let shader = shader_random(&mut Random::from_seed(seed), "random", seed.0 % 2 == 1, DEPTH_MAX);
        readers_take("generated", &shader).map(|_| ())
    });
}

/// Each table over a function of three blocks after each other is refused by the rule it breaks.
#[test]
fn a_table_that_does_not_nest_is_refused() {
    let region = |kind, start, end| Region { kind, start, end, merge: BLOCK_NONE, again: BLOCK_NONE };
    let refused = |regions: Vec<Region>, text: &str| {
        let gives = (Type::VOID, Vec::new());
        let mut shader = Draft::new().finish(Stage::Compute, gives, PLAIN, |_, builder| {
            for _ in 0..2 {
                let next = builder.label();
                builder.jump(next.block(), &[]);
                builder.label_begin(next, &[]);
            }
            builder.return_value(None);
        });
        shader.regions = vec![regions];
        let rule = refusal(&shader);
        assert!(rule.contains(text), "`{rule}` says nothing of `{text}`");
    };
    refused(vec![region(RegionKind::Block, 1, 4)], "lies outside the function");
    refused(vec![Region { merge: 1, ..region(RegionKind::Block, 0, 2) }], "another block than its last one's next");
    refused(vec![region(RegionKind::If, 0, 2)], "ends in no such choice");
    refused(vec![region(RegionKind::Block, 0, 2), region(RegionKind::Block, 1, 3)], "crosses the end");
    refused(vec![Region { again: 2, ..region(RegionKind::Loop, 0, 2) }], "no block of its own to continue in");
    refused(vec![region(RegionKind::Block, 0, 3); REGION_DEPTH_MAX + 1], "nest deeper than");
}

/// A counted loop checks its limit in the block that goes on to the next iteration, R-067. A check may leave the
/// function, which no SPIR-V continue block does, so that block stands in the loop's body.
#[test]
fn a_check_where_a_loop_repeats_stands_outside_the_continue_block() {
    let gives = (Type::VOID, Vec::new());
    let mut shader = Draft::new().finish(Stage::Compute, gives, PLAIN, |_, builder| {
        let (head, body, again, end) = (builder.label(), builder.label(), builder.label(), builder.label());
        let count = builder.local(U32);
        let zero = builder.integer(Class::U32, 0);
        builder.store(U32, count, zero);
        builder.jump(head.block(), &[]);
        builder.label_begin(head, &[]);
        let done = builder.load(U32, count);
        let ten = builder.integer(Class::U32, 10);
        let is_left = builder.compare(Opcode::CompareLessEqual, ten, done);
        builder.branch(is_left, (end.block(), &[]), (body.block(), &[]));
        builder.label_begin(body, &[]);
        builder.jump(again.block(), &[]);
        builder.label_begin(again, &[]);
        let done = builder.load(U32, count);
        let limit = builder.integer(Class::U32, 20);
        let holds = builder.compare(Opcode::CompareLess, done, limit);
        builder.check(holds, TrapKind::Limit, None);
        let one = builder.integer(Class::U32, 1);
        let next = builder.binary(Opcode::AddWrap, U32, done, one);
        builder.store(U32, count, next);
        builder.jump(head.block(), &[]);
        builder.label_begin(end, &[]);
        builder.return_value(None);
    });
    let repeated = Region { kind: RegionKind::Loop, start: 1, end: 4, merge: 4, again: 3 };
    let choice = Region { kind: RegionKind::If, start: 1, end: 2, merge: 2, again: BLOCK_NONE };
    shader.regions = vec![vec![repeated, choice]];
    readers_take("checked_loop", &shader).unwrap_or_else(|error| panic!("{error}"));
}
