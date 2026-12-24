//! The rows of `context.live` for what a program keeps itself and an interface shows: a text view, a node canvas. Such a
//! value has no constructor and no end that could list it, so the interface lists it while it is on screen. The row
//! opens with the first pass that draws the widget, stays the same object from frame to frame, and closes with the first
//! that does not.
//!
//! ```nya
//! let object := interface.listing.row(&TEXT_VIEW, widget.id, label, interface.pass(), site);
//! context.live.set(object, NUMBER_BYTES, bytes);
//! ```
//!
//! An interface that is no longer drawn at all keeps its last rows until it is destroyed, as its own row does.
scope listing;

const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";

/// One more on screen at once is drawn as ever and not listed.
pub const ROWS_MAX: u64 = 32;

const Row := struct {
    widget: u64;
    /// The last that drew it.
    pass: u64;
    object: live.Object;
};

pub const Listing := struct {
    rows: list.Fixed(Row, ROWS_MAX) = .{};
    is_full_logged: b8 = false;
};

/// The row of `widget`, for a pass that draws it. `.{}`, which every call of `context.live` accepts, where there is no
/// room. `name` is the widget's label and never what a person typed.
pub const Listing.row := fn(
    listing: *mut Listing,
    kind: *live.Kind,
    widget: u64,
    name: String,
    pass: u64,
    site: meta.Location,
) -> live.Object {
    for row in listing.rows.view() {
        if row.widget == widget {
            row.pass = pass;
            return row.object;
        }
    }
    if listing.rows.count == ROWS_MAX {
        if not listing.is_full_logged {
            listing.is_full_logged = true;
            log.warn("more views on screen than the live view lists", .{ kind = kind.name, name, rows_max = ROWS_MAX });
        }
        return .{};
    }
    let object := context.live.open(kind, name, site);
    _ = listing.rows.push(.{ widget, pass, object });
    return object;
};

/// At the end of a pass that draws: closes the rows of what it did not draw.
pub const Listing.settle := fn(listing: *mut Listing, pass: u64) {
    for row in listing.rows.view() {
        if row.pass != pass {
            context.live.close(row.object);
        }
    }
    listing.rows.retain(fn[pass](row) row.pass == pass);
    if listing.rows.count < ROWS_MAX {
        listing.is_full_logged = false;
    }
};

/// With the interface it belongs to.
pub const Listing.close := fn(listing: *mut Listing) {
    for row in listing.rows.view() {
        context.live.close(row.object);
    }
    listing.rows.clear();
};
