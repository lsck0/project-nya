//! Literals that take their type from their place.

use super::indexing::assert_refused;

/// A storage's literal gives every element, no more and no fewer, R-280.
#[test]
fn a_storage_literal_of_another_count_is_one_error() {
    for items in ["1, 2", "1, 2, 3, 4, 5"] {
        let storage = format!("meta.storage_literal(meta.storage(s32, 4), .{{ {items} }})");
        let statement = format!("    let values: s32[4] = meta.storage_literal(s32[4], .{{ items = {storage} }});");
        assert_refused("", &[("N0012", &statement)]);
    }
}
