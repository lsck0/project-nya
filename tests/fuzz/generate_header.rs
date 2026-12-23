//! `crates/fuzz/src/generate_header.rs`: one seed gives one header, and the seeds reach every form it has.

use fuzz::generate_header::header_random;
use harness::sim::{Random, Seed};

const SEEDS: u64 = 200;
const FORMS: &[&str] =
    &["typedef struct", "typedef union", "enum", "tail[];", "aligned(16)", "aligned_down", " : ", "(*", "#define"];

#[test]
fn generated_headers_repeat_from_their_seed_and_reach_every_form() {
    let header_of = |seed| header_random(&mut Random::from_seed(Seed(seed)));
    let headers: Vec<String> = (0..SEEDS).map(header_of).collect();
    assert!((0..SEEDS).map(header_of).eq(headers.iter().cloned()), "a seed gives its header again");
    for form in FORMS {
        // The typedefs every header opens with hold some of them.
        let held = headers.iter().filter(|header| header.split_once("\n\n").is_some_and(|(_, own)| own.contains(form)));
        assert!(held.count() > 0, "no seed gives `{form}`");
    }
}
