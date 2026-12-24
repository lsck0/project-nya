//! Holds what a client sends to what its fields state with `#validate.Field`.
//!
//! ```nya
//! pub const RoomNew := struct {
//!     #validate.Field.{ length_min = 1, length_max = 80 }
//!     name: String;
//!     #validate.Field.{ minimum = 1, maximum = 64 }
//!     seats: u32;
//!     owner: Email; // a type whose `parse` refuses what is none needs no rule
//! };
//! ```
//!
//! A route's `query` and `request` are held to them before the handler runs, every wrong field is named in the answer,
//! and the OpenAPI document states them.
scope rules;

const error := scope "std/error";
const http := scope "std/http";
const validate := scope "std/validate";

/// Notes every field of `value` that breaks its rule and refuses with `status` where one does.
pub const enforce := fn(value: *$T, status: http.Status, exchange: *mut http.Exchange) -> Result(void, error.Error) {
    let mut found := Found.{ exchange };
    validate.visit(
        value,
        fn[mut found](broken) {
            found.note(broken.path, broken.message);
        },
    );
    if found.count == 0 {
        return .value(.{});
    }
    return exchange.refuse(status, if found.count == 1 { found.first } else { f"{found.count} fields are wrong" });
};

/// Counted apart from the exchange's own notes, which stop at a bound and leave one out for want of memory.
const Found := struct {
    exchange: *mut http.Exchange;
    count: u64 = 0;
    first: String = "";
};

const Found.note := fn(found: *mut Found, path: String, message: String) {
    if found.count == 0 {
        found.first = f"'{path}' {message}";
    }
    found.count += 1;
    found.exchange.field_note(path, message);
};
