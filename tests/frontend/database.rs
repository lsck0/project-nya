//! Names resolved on demand in any order, R-198, for compile time code: a constant using what is declared below it,
//! or in another module, and a value that needs itself, the one real cycle, reported from the step with the smallest
//! stable key alike under every schedule.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedEnvironment};

use super::check::{STD_PATH, check_run, platform_with_std};
use super::constant::diagnostic_text;

/// The second file of the module test, beside `main.nl` in its project root.
const SIZES_PATH: &str = "/project/sizes.nl";
const SIZES_SOURCE: &[u8] = b"scope sizes;

pub const size_make := fn(base: u64) -> u64 {
    return base + 4;
};
";

/// The schedule seeds the cycle's diagnostic is compared under.
const SCHEDULE_SEEDS: u64 = 100;
/// The simulated workers of each schedule, so several threads race to find the cycle.
const SCHEDULE_THREADS: usize = 8;

/// `platform_with_std` whose `SimulatedExecutor` runs `SCHEDULE_THREADS` workers.
fn platform_threaded(seed: Seed) -> Platform {
    let standard = vec![("NYA_STD".to_owned(), STD_PATH.to_owned())];
    let environment = SimulatedEnvironment::new(Vec::new(), standard, SCHEDULE_THREADS);
    Platform { environment: Arc::new(environment), ..platform_with_std(seed) }
}

fn below_source(cells: u64) -> Vec<u8> {
    format!(
        "scope main;

const TOTAL: u64 = total_make();

const total_make := fn() -> u64 {{
    return BASE * 3;
}};

const BASE: u64 = base_make();

const base_make := fn() -> u64 {{
    return 2;
}};

const cells_total := fn(cells: u8[TOTAL]) -> u8[{cells}] {{
    return cells;
}};
"
    )
    .into_bytes()
}

#[test]
fn r198_compile_time_code_uses_declarations_below_it() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, &below_source(6));
    assert_eq!((code, diagnostics.len()), (0, 0), "TOTAL is 6 through what is declared below: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &below_source(7));
    assert_eq!((code, diagnostics.len()), (1, 1), "u8[TOTAL] is no u8[7]: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(16), "the error is at the return");
}

fn sized_source(cells: u64) -> Vec<u8> {
    format!(
        "scope main;

const sizes := scope \"sizes\";

const cells_sized := fn(cells: u8[SIZED]) -> u8[{cells}] {{
    return cells;
}};

const SIZED: u64 = sizes.size_make(5);
"
    )
    .into_bytes()
}

#[test]
fn r198_compile_time_code_uses_declarations_in_another_module() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(SIZES_PATH), SIZES_SOURCE).expect("the simulated file system writes");
    let (_, code, diagnostics) = check_run(&platform, &sized_source(9));
    assert_eq!((code, diagnostics.len()), (0, 0), "SIZED is 9 through another module's function: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &sized_source(10));
    assert_eq!((code, diagnostics.len()), (1, 1), "u8[SIZED] is no u8[10]: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(6), "the error is at the return");
}

/// A cycle declared from its largest stable key, `main.ZULU`, through `main.yankee_read() -> u64` to the smallest,
/// `main.ALPHA`, which is neither the first declared nor the first a reader in file order meets.
const CYCLE_SOURCE: &[u8] = b"scope main;

const ZULU: u64 = yankee_read();

const yankee_read := fn() -> u64 {
    return ALPHA + 1;
};

const ALPHA: u64 = ZULU * 2;
";

#[test]
fn r198_constant_value_needing_itself_is_one_error_naming_each_step() {
    let (_, code, first) = check_run(&platform_threaded(Seed(0)), CYCLE_SOURCE);
    assert_eq!((code, first.len()), (1, 1), "a value that needs itself is one error: {first:?}");
    let text = diagnostic_text(&first[0]);
    let position = |step: &str| text.find(step).unwrap_or_else(|| panic!("the cycle names the step `{step}`: {text}"));
    let start = position("ALPHA");
    for step in ["ZULU", "yankee_read"] {
        assert!(
            start < position(step),
            "the report starts at `ALPHA`, the smallest stable key, before `{step}`: {text}"
        );
    }
    for seed in 1..SCHEDULE_SEEDS {
        let (_, code, diagnostics) = check_run(&platform_threaded(Seed(seed)), CYCLE_SOURCE);
        assert_eq!(code, 1, "schedule seed {seed}");
        assert_eq!(diagnostics, first, "the cycle's diagnostic under schedule seed {seed}");
    }
}
