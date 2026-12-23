//! Typed indices into data-oriented storage: `Index(T)` names an element of any run of `T`, survives the growth that
//! moves it, and is a type error on a run of anything else. It carries no container, so a read names the storage.
scope index;

const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const list := scope "std/list";
const meta := scope "std/meta";
const text := scope "std/text";

/// `W` is `u8`, `u16`, `u32` or `u64`; its maximum is no index, so `?Index(T)` costs no byte.
@niche(Self.W.maximum)
pub const Index := struct(T: type, W: type = u32) {
    position: W;
} requires W: Unsigned;

/// A pointer as the signed byte offset from its own address to its target, for a blob that is mapped, serialized or
/// kept across a hot reload: the blob moves as a whole and the offset still holds. Fill the storage first and `set` it
/// there. A copy to another place would point elsewhere, so it is not `Plain`. One that was never set points to itself.
@not(Plain)
pub const Relative := struct(T: type, W: type = s32) {
    offset: W = 0;
} requires W: Signed;

pub const Relative.get := fn(relative: *Relative($T, $W)) -> *T {
    let own := meta.cast(*u8, relative);
    return meta.cast(*T, meta.element(own, convert.truncate(u64, relative.offset)));
};

/// Traps with kind `overflow` when `target` is further away than `W` reaches.
pub const Relative.set := fn(relative: *mut Relative($T, $W), target: *T) {
    let distance := convert.truncate(s64, meta.address(target) -% meta.address(relative));
    let .some(offset) := convert.checked(W, distance) else {
        meta.trap(.overflow, f"a relative pointer of {meta.size_of(W)} bytes does not reach {distance} bytes");
    };
    relative.offset = offset;
};

/// `#5`, which no plain number prints as.
pub const Index.format := fn(at: *Index($T, $W), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"#{at.position}")!;
};

@precedence(.range)
pub const (_ .. _) := fn(start: Index($T, $W), end: Index(T, W)) -> Range(Index(T, W)) {
    return .{ start, end };
};

@precedence(.range)
pub const (_ ..= _) := fn(start: Index($T, $W), end: Index(T, W)) -> RangeInclusive(Index(T, W)) {
    return .{ start, end };
};

pub const (_[_]) := fn(items: *list.DynamicArray($T), at: Index(T, $W)) -> *T {
    return &items.items[at.position];
};

pub const (_[_]) := fn(items: *mut list.DynamicArray($T), at: Index(T, $W)) -> *mut T {
    return &mut items.items[at.position];
};

pub const (_[_]) := fn(items: *Array($T, $count), at: Index(T, $W)) -> *T {
    return &(*items)[at.position];
};

pub const (_[_]) := fn(items: *mut Array($T, $count), at: Index(T, $W)) -> *mut T {
    return &mut (*items)[at.position];
};

pub const (_[_]) := fn(items: Slice(*$T), at: Index(T, $W)) -> *T {
    return &items[at.position];
};

pub const (_[_]) := fn(items: Slice(*mut $T), at: Index(T, $W)) -> *mut T {
    return &mut items[at.position];
};

pub const (_[_]) := fn(items: *list.DynamicArray($T), run: Range(Index(T, $W))) -> Slice(*T) {
    return items.items[run.start.position .. run.end.position];
};

pub const (_[_]) := fn(items: *mut list.DynamicArray($T), run: Range(Index(T, $W))) -> Slice(*mut T) {
    return items.items[run.start.position .. run.end.position];
};

pub const (_[_]) := fn(items: *Array($T, $count), run: Range(Index(T, $W))) -> Slice(*T) {
    return (*items)[run.start.position .. run.end.position];
};

pub const (_[_]) := fn(items: *mut Array($T, $count), run: Range(Index(T, $W))) -> Slice(*mut T) {
    return (*items)[run.start.position .. run.end.position];
};

pub const (_[_]) := fn(items: Slice(*$T), run: Range(Index(T, $W))) -> Slice(*T) {
    return items[run.start.position .. run.end.position];
};

pub const (_[_]) := fn(items: Slice(*mut $T), run: Range(Index(T, $W))) -> Slice(*mut T) {
    return items[run.start.position .. run.end.position];
};
