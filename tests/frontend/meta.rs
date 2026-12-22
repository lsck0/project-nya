//! `crates/frontend/src/meta.rs`: the meta primitives, `meta.storage_literal` among them, through `nya check`.

use harness::sim::Seed;

use super::check::{assert_checks, assert_one_error_at, line_containing, platform_with_std, with_meta};

/// A struct for `meta.storage_literal` to build from named fields.
const READING: &str = "const Reading := struct {
    sensor: u32;
    value: s64;
};

";

#[test]
fn r280_storage_literal_builds_named_fields_or_a_storage_from_a_list() {
    let platform = platform_with_std(Seed(0));
    let built = with_meta(&format!(
        "{READING}const main := fn() {{
    let reading: Reading = meta.storage_literal(Reading, .{{ sensor = 7, value = 10 }});
    let items: meta.storage(s64, 3) = meta.storage_literal(meta.storage(s64, 3), .{{ 10, 20, 30 }});
    let values: s64[3] = meta.storage_literal(s64[3], .{{ items = items }});
    let empty: Slice(*s64) = meta.storage_literal(Slice(*s64), .{{}});
    let writing: Slice(*mut s64) = meta.storage_literal(Slice(*mut s64), .{{}});
    let none: u64 = writing.count;
}};
"
    ));
    assert_checks(
        &platform,
        built.as_bytes(),
        "a struct from named fields, a storage from a list, an array from its storage, both slices from `.{}`",
    );
    let listed_struct = with_meta(&format!(
        "{READING}const main := fn() {{
    let reading: Reading = meta.storage_literal(Reading, .{{ 7, 10 }});
}};
"
    ));
    assert_one_error_at(
        &platform,
        listed_struct.as_bytes(),
        line_containing(&listed_struct, "meta.storage_literal(Reading"),
        "a struct builds from named fields",
    );
    let named_storage = with_meta(
        "const main := fn() {
    let items: meta.storage(s64, 2) = meta.storage_literal(meta.storage(s64, 2), .{ first = 10, second = 20 });
};
",
    );
    assert_one_error_at(
        &platform,
        named_storage.as_bytes(),
        line_containing(&named_storage, "meta.storage_literal(meta.storage"),
        "a storage builds from a list",
    );
}
