//! A count that only goes on, for what must happen once under a key. It stands in a page of its own beside every arena,
//! so an arena's snapshot, a history of `engine/rewind` and a file written from either do not hold it and cannot take
//! it back. Memory that was put back remembers an older count than the page has, and the next use of it traps.
scope counter;

const atomic := scope "std/atomic";
const log := scope "std/log";
const meta := scope "std/meta";
const page := scope "std/os/page";
const raw := scope "std/os/raw";

pub const ID_BYTES: u64 = 16;

/// What the page holds.
const Place := struct {
    reservation: page.Reservation;
    id: u8[ID_BYTES];
    next: atomic.Atomic(u64);
};

pub const CreateError := union {
    /// The target has no pages of its own, as the web, so nothing there stands beside the arenas. A count inside one
    /// would go back with it, and a number would come twice.
    unsupported;
    out_of_memory;
};

/// It lives where its owner does, and one place owns it: two copies trap once either went on.
@opaque
pub const Counter := struct {
    /// `.none` once it was destroyed.
    place: ?*mut Place;
    id: u8[ID_BYTES];
    /// `Place.next` as this one left it.
    next: u64;
};

/// `id` is 16 bytes no other counter has. They tell its page from whatever stands at the same address once it is gone,
/// in this run or in another that reads a saved one, and are no secret.
pub const Counter.create := fn(id: Slice(*u8)) -> Result(Counter, CreateError) {
    if not page.IS_SUPPORTED {
        log.error("this target has no memory beside its arenas, so nothing here counts what must happen once");
        return .error(.unsupported);
    }
    let mut kept: u8[ID_BYTES] = .{};
    for index in 0 .. ID_BYTES {
        kept[index] = id[index];
    }
    let mut reservation := page.reserve(meta.size_of(Place)).or_error(.out_of_memory)!;
    defer(.error) reservation.release();
    reservation.commit(0 .. meta.size_of(Place)).or_error(.out_of_memory)!;
    let place := raw.typed(Place, reservation.bytes.start);
    *place = .{ reservation, id = kept, next = .{ value = 0 } };
    return Counter.{ place = .some(place), id = kept, next = 0 };
};

/// The number that comes next, from 0.
pub const Counter.peek := fn(counted: *Counter) -> u64 {
    return counted.next;
};

/// Gives the next number, which nobody gets twice. Two threads at one counter trap, and so does the last number of 64
/// bits.
pub const Counter.advance := fn(counted: *mut Counter) -> u64 {
    let place := counted.found();
    let number := counted.next;
    if place.next.compare_exchange(number, number + 1, .relaxed) is .error(_) {
        gone_back();
    }
    counted.next = number + 1;
    return number;
};

/// Traps when the counter was put back, for a use that takes no number.
pub const Counter.check := fn(counted: *Counter) {
    if counted.found().next.load(.relaxed) != counted.next {
        gone_back();
    }
};

/// Gives the page back, and does nothing to one that is destroyed.
#resource.Release
pub const Counter.destroy := fn(counted: *mut Counter) {
    if counted.place is .none {
        return;
    }
    let mut reservation := counted.found().reservation;
    counted.place = .none;
    reservation.release();
};

/// The page of one that was destroyed and then put back is gone, so reading it ends the program with `fault`, or with
/// the trap here when something else stands there by now.
const Counter.found := fn(counted: *Counter) -> *mut Place {
    let .some(place) := counted.place else {
        meta.trap(.handle, "a counter was used after its destroy");
    };
    if place.id != counted.id {
        meta.trap(.handle, "a counter was put back after its destroy, or comes from another run");
    }
    return place;
};

/// Kept in every build, as every trap of kind `handle` is: to go on would use a number again.
const gone_back := fn() -> noreturn {
    meta.trap(.handle, "a counter was put back to an earlier state, or two threads used it at once");
};
