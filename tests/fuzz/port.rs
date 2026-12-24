//! The first port probe, R-191: `std/random`'s `random.Nyangine`, the generator core of nyangine's
//! `math/math_random.c` ported by R-190's table, its state step and integer draws, against its C twin for 100 seeds.
//! Each side fills bytes with its generator's `gen_bytes`, `nya_rng_gen_bytes` in C, eight at a time as one draw and
//! then in runs of 1, 3, 13 and 1000 bytes that leave the buffer's cursor off an eight-byte boundary and cross a
//! refill, and writes them as they are, then the bits of each stateless `draw(key, index)`, lowest byte first, the
//! nya side its `u64` as it lies in memory on the little-endian hosts. The test compares the draws as `u64` values and
//! the runs as bytes, never as text, and writes the twin's `clang` version to standard error on every run.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use fuzz::port::{Probe, twin_run};
use harness::sim::{Platform, ProcessCommand, Random, Seed, SimulatedConsole};

const PROBE_DIRECTORY: &str = "target/fuzz/port/random_nyangine";
const SEED_COUNT: u64 = 100;
/// Eight-byte draws per seed: past two refills of the generator's 1024-byte buffer of 128 draws.
const DRAWS_PER_SEED: u64 = 300;
/// The runs of bytes drawn after the eight-byte draws, none a multiple of eight: the 300 draws leave the cursor at
/// byte 352 of the buffer, and the last run crosses the refill at 1024.
const RUN_SIZES: [u64; 4] = [1, 3, 13, 1000];
/// The bytes of the largest run, the size of the nya side's buffer.
const RUN_SIZE_MAX: u64 = 1000;
/// Stateless `draw(key, index)` calls per seed, over the indices from 0.
const KEYED_DRAWS_PER_SEED: u64 = 8;
/// The longest nyangine seed, in hex digits.
const SEED_DIGITS_MAX: u64 = 64;
const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

/// The ported file and the nyangine commit it is ported from, PROJECT_SPEC, What exists.
const RANDOM_FILE: &str = "src/nyangine-std/math/math_random.c";
const RANDOM_COMMIT: &str = "44517b5773879ecdab25c6a1f8ee0351fa5047d1";

/// One seed of the probe: the hex digits nyangine seeds a generator with and the key of the stateless draws.
struct ProbeSeed {
    digits: String,
    key: u64,
}

/// The probe's seeds: the first of the longest length, the second of one digit, the rest of a drawn length, each
/// uppercase hex as nyangine's seed check requires.
fn probe_seeds() -> Vec<ProbeSeed> {
    (0..SEED_COUNT)
        .map(|index| {
            let mut random = Random::from_seed(Seed(index));
            let length = match index {
                0 => SEED_DIGITS_MAX,
                1 => 1,
                _ => 1 + random.below(SEED_DIGITS_MAX),
            };
            let digits = (0..length).map(|_| char::from(HEX_DIGITS[random.below(16) as usize])).collect();
            ProbeSeed { digits, key: random.next_u64() }
        })
        .collect()
}

/// The nya side: for each seed, `DRAWS_PER_SEED` eight-byte `gen_bytes` draws of `random.Nyangine` seeded with it,
/// then a run of each of `RUN_SIZES`, then `random.Nyangine.draw(key, index)` for each index below
/// `KEYED_DRAWS_PER_SEED`. `nya_rng_gen_bytes(rng, buffer, size)` is the attached `gen_bytes` over a writing slice,
/// R-185, R-277, and `nya_rng_create(.seed = seed)` takes an options struct, R-205.
fn nya_program(seeds: &[ProbeSeed]) -> String {
    let mut calls = String::new();
    for seed in seeds {
        writeln!(calls, "    probe(\"{}\", {});", seed.digits, seed.key).expect("a String takes the call");
    }
    let mut runs = String::new();
    for size in RUN_SIZES {
        writeln!(runs, "    generator.gen_bytes(buffer[0..{size}]);\n    bytes_write(buffer[0..{size}]);")
            .expect("a String takes the run");
    }
    let zeros = vec!["0"; RUN_SIZE_MAX as usize].join(", ");
    format!(
        r#"scope main;

const random := scope "std/random";

@c_import(.{{ library = "c", symbol = "write" }})
const write_bytes: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

@c_import(.{{ library = "c", symbol = "write" }})
const write_bits: fn(descriptor: s32, bits: *u64, count: u64) -> s64;

/// Writes `bytes` to standard output as they are.
const bytes_write := fn(bytes: Slice(*u8)) {{
    write_bytes(1, bytes.start, bytes.count);
}};

/// Writes the eight bytes of `value` to standard output as they lie in memory, the lowest first on both hosts.
const bits_write := fn(value: u64) {{
    let bits := value;
    write_bits(1, &bits, 8);
}};

const probe := fn(seed: String, key: u64) {{
    let mut generator := random.Nyangine.create(.{{ seed }});
    let mut buffer: u8[{RUN_SIZE_MAX}] = .{{ {zeros} }};
    let mut count: u64 = 0;
    while count < {DRAWS_PER_SEED} {{
        generator.gen_bytes(buffer[0..8]);
        bytes_write(buffer[0..8]);
        count = count + 1;
    }}
{runs}    let mut index: u64 = 0;
    while index < {KEYED_DRAWS_PER_SEED} {{
        bits_write(random.Nyangine.draw(key, index));
        index = index + 1;
    }}
}};

const main := fn() {{
{calls}}};
"#
    )
}

/// The C side, the same calls into nyangine's `math_random.h`: a draw is eight bytes of `nya_rng_gen_bytes`, and each
/// run as many as its size.
fn c_driver(seeds: &[ProbeSeed]) -> String {
    let mut calls = String::new();
    for seed in seeds {
        writeln!(calls, "    probe(\"{}\", {}ULL);", seed.digits, seed.key).expect("a String takes the call");
    }
    let sizes = RUN_SIZES.map(|size| size.to_string()).join(", ");
    format!(
        r#"#include "nyangine-std/math/math_random.h"

#include <stdio.h>

static void bits_write(u64 value) {{
    for (u64 shift = 0; shift < 64; shift += 8) putchar((int)((value >> shift) & 255));
}}

static void probe(const char* seed, u64 key) {{
    NYA_RNG rng = nya_rng_create(.seed = seed);
    for (u64 count = 0; count < {DRAWS_PER_SEED}; count++) {{
        u64 value;
        nya_rng_gen_bytes(&rng, (u8*)&value, sizeof(value));
        bits_write(value);
    }}
    static u8 run[{RUN_SIZE_MAX}];
    static const u64 sizes[] = {{ {sizes} }};
    for (u64 size = 0; size < sizeof(sizes) / sizeof(sizes[0]); size++) {{
        nya_rng_gen_bytes(&rng, run, sizes[size]);
        fwrite(run, 1, sizes[size], stdout);
    }}
    for (u64 index = 0; index < {KEYED_DRAWS_PER_SEED}; index++) bits_write(nya_rng_draw(key, index));
}}

int main(void) {{
{calls}    return 0;
}}
"#
    )
}

/// What one seed of the probe wrote: its eight-byte draws as `u64` values, its runs of `RUN_SIZES` bytes, and its
/// stateless draws as `u64` values.
#[derive(PartialEq, Eq, Debug)]
struct SeedOutput {
    draws: Vec<u64>,
    runs: Vec<Vec<u8>>,
    keyed: Vec<u64>,
}

/// The bytes of one seed's runs.
const RUN_BYTES: u64 = RUN_SIZES[0] + RUN_SIZES[1] + RUN_SIZES[2] + RUN_SIZES[3];
/// The bytes one seed writes.
const SEED_BYTES: u64 = 8 * DRAWS_PER_SEED + RUN_BYTES + 8 * KEYED_DRAWS_PER_SEED;

/// The `u64` values whose bits `bytes` holds, lowest byte first.
fn words(bytes: &[u8]) -> Vec<u64> {
    let (chunks, rest) = bytes.as_chunks::<8>();
    assert!(rest.is_empty(), "whole draws");
    chunks.iter().map(|chunk| u64::from_le_bytes(*chunk)).collect()
}

/// One side's output split per seed, each seed's `SEED_BYTES` in the order they were written.
fn seed_outputs(side: &str, bytes: &[u8]) -> Vec<SeedOutput> {
    assert_eq!(bytes.len() as u64, SEED_BYTES * SEED_COUNT, "the {side} side writes {SEED_BYTES} bytes per seed");
    bytes
        .chunks(SEED_BYTES as usize)
        .map(|seed| {
            let (draws, mut rest) = seed.split_at(8 * DRAWS_PER_SEED as usize);
            let runs = RUN_SIZES
                .iter()
                .map(|&size| {
                    let (run, after) = rest.split_at(size as usize);
                    rest = after;
                    run.to_vec()
                })
                .collect();
            SeedOutput { draws: words(draws), runs, keyed: words(rest) }
        })
        .collect()
}

/// Builds the nya side with `nya build` on the real platform and runs its executable: its standard output.
fn nya_run(source: &str) -> Vec<u8> {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    let directory = Path::new(PROBE_DIRECTORY).join("nya");
    let source_path = directory.join("main.nl");
    platform.files.write(&source_path, source.as_bytes()).expect("the program writes");
    let arguments = ["build".to_owned(), source_path.to_string_lossy().into_owned()];
    let code = cli::run(&arguments, &platform);
    assert_eq!(code, 0, "nya build of the probe: {}", String::from_utf8_lossy(&console.output()));
    let command = ProcessCommand {
        program: directory.join("out/bin/main"),
        arguments: Vec::new(),
        directory: None,
        environment: Vec::new(),
    };
    let output = platform.processes.run(&crate::process::core_limited(&command)).expect("the probe executable runs");
    assert_eq!(output.code, Some(0), "the probe exits 0: {}", String::from_utf8_lossy(&output.stderr));
    output.stdout
}

#[test]
fn r191_random_nyangine_probe_equals_c_twin_for_100_seeds() {
    let seeds = probe_seeds();
    let nya = seed_outputs("nya", &nya_run(&nya_program(&seeds)));
    let platform = Platform::real();
    let driver = c_driver(&seeds);
    let probe = Probe { file: RANDOM_FILE, commit: RANDOM_COMMIT, driver: &driver };
    let twin =
        twin_run(&platform, &probe, &Path::new(PROBE_DIRECTORY).join("c")).unwrap_or_else(|error| panic!("{error}"));
    platform.console.error_write(format!("r191: the C twin built with {}\n", twin.clang_version).as_bytes());
    assert!(twin.clang_version.starts_with("clang version "), "the twin's clang: {}", twin.clang_version);
    assert!(
        twin.compile_arguments.iter().any(|argument| argument == "-ffp-contract=off"),
        "the twin builds with `-ffp-contract=off`: {:?}",
        twin.compile_arguments
    );
    let c = seed_outputs("C", &twin.stdout);
    for (index, seed) in seeds.iter().enumerate() {
        assert_eq!(
            nya[index], c[index],
            "seed {index}, \"{}\" with key {}, against the twin built by {}",
            seed.digits, seed.key, twin.clang_version
        );
    }
}
