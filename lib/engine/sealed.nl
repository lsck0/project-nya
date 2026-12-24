//! Arenas nothing fits into, for a context that must not allocate: a thread with a deadline, or callbacks that several
//! threads run at once in one context, where a push would be a race. A push from one thread fails instead. In a build
//! that counts allocations two at the same moment trap, so what several threads run there may not push at all.
scope sealed;

const arena := scope "std/arena";
const contexts := scope "std/context";
const meta := scope "std/meta";

pub const Sealed := struct {
    allocator: arena.Arena;
    temporary: arena.Arena;
};

pub const Sealed.create := fn(site: meta.Location = meta.caller()) -> Result(Sealed, arena.OutOfMemory) {
    let mut allocator := arena.Arena.create(.{ name = "sealed", capacity_bytes = 0 }, site)!;
    defer(.error) allocator.destroy(site);
    let temporary := arena.Arena.create(.{ name = "sealed temporary", capacity_bytes = 0 }, site)!;
    return .value(.{ allocator, temporary });
};

/// After the last call that saw a context of it.
#resource.Release
pub const Sealed.destroy := fn(sealed: *mut Sealed, site: meta.Location = meta.caller()) {
    sealed.temporary.destroy(site);
    sealed.allocator.destroy(site);
};

/// `context.for_thread` with these arenas, which stay where they are for as long as it is used.
pub const Sealed.context_make := fn(sealed: *mut Sealed) -> contexts.Context {
    let mut made := context.for_thread(.{ allocator = .some(&mut sealed.allocator) });
    made.temporary = &mut sealed.temporary;
    return made;
};
