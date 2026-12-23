//! `type_layout`, R-330: a type's size, alignment and the places of its parts, one answer for the lowering, the
//! interpreter and `meta.type_info`. A plain struct lies in declaration order at natural alignment with C's padding; a
//! union is its tag, the smallest integer that numbers its variants, then one payload area at the largest alignment of
//! its payloads. Every target of R-002 has 8-byte pointers and these scalar alignments, so the layout names no target
//! until one differs.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::Arc;

use crate::check::{Db, SignatureKind, Type, TypeKey};
use crate::database::{Declaration, declaration_index, declaration_layout, declaration_signature};
use crate::lang::Scalar;

/// The size and alignment of a pointer and of a function value, which is a function's address.
const POINTER_BYTES: u32 = 8;

/// The largest size of a type, R-330: its bits still fit the 64-bit count LLVM measures a type with.
pub const SIZE_MAX: u64 = (1 << 61) - 1;

/// The most bytes of stack slots a function has, R-330: what a signed 32-bit displacement reaches from the stack
/// pointer.
pub const FRAME_BYTES_MAX: u64 = i32::MAX as u64;

/// What a type's bytes hold.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LayoutKind {
    /// No bytes: the error type, a declaration in error, `void`.
    Empty,
    /// A type without a value, R-060: a union no variant of which can be built, or a struct holding such a type by value.
    Never,
    Scalar(Scalar),
    /// A pointer or a function value.
    Pointer,
    /// Each field's offset, in declaration order.
    Struct {
        offsets: Vec<u64>,
    },
    /// The tag at offset 0, numbering the variants in declaration order, and where every variant's payload lies.
    Union {
        tag: Scalar,
        payload_offset: u64,
    },
    /// A type that holds itself by value, R-198, which has no size.
    Cyclic,
    /// A type past `SIZE_MAX`, or one that holds such a type by value.
    TooLarge,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TypeLayout {
    pub size: u64,
    pub align: u32,
    pub kind: LayoutKind,
}

const _: () = assert!(size_of::<LayoutKind>() == 24);
const _: () = assert!(size_of::<TypeLayout>() == 40);

impl TypeLayout {
    const fn of(size: u64, align: u32, kind: LayoutKind) -> Self {
        Self { size, align, kind }
    }

    /// The answer of every type of a cycle, so it does not depend on where the cycle was entered.
    pub const fn cyclic() -> Self {
        Self::of(0, 1, LayoutKind::Cyclic)
    }

    const fn too_large() -> Self {
        Self::of(0, 1, LayoutKind::TooLarge)
    }
}

/// The offsets, size and alignment of parts laid out in order, each a size and an alignment: C's rule. `None` when
/// they end past `SIZE_MAX`.
pub fn parts_place(parts: impl IntoIterator<Item = (u64, u32)>) -> Option<(Vec<u64>, u64, u32)> {
    let (mut end, mut align) = (0u64, 1u32);
    let mut offsets = Vec::new();
    for (part_size, part_align) in parts {
        let offset = end.checked_next_multiple_of(u64::from(part_align))?;
        end = offset.checked_add(part_size)?;
        align = align.max(part_align);
        offsets.push(offset);
    }
    let size = end.checked_next_multiple_of(u64::from(align)).filter(|&size| size <= SIZE_MAX)?;
    Some((offsets, size, align))
}

/// The smallest unsigned integer that numbers `count` variants.
pub fn tag_of(count: usize) -> Scalar {
    match count {
        0..=0x100 => Scalar::U8,
        0x101..=0x1_0000 => Scalar::U16,
        _ => Scalar::U32,
    }
}

/// A union of `payloads`, one per variant, a variant without one `(0, 1)`: a struct of the tag and an area as large as
/// the largest payload at the largest alignment.
pub fn union_place(payloads: &[(u64, u32)]) -> TypeLayout {
    let tag = tag_of(payloads.len());
    let tag_bytes = tag.bits() / 8;
    let area_size = payloads.iter().map(|payload| payload.0).max().unwrap_or(0);
    let area_align = payloads.iter().map(|payload| payload.1).max().unwrap_or(1);
    match parts_place([(u64::from(tag_bytes), tag_bytes), (area_size, area_align)]) {
        Some((offsets, size, align)) => {
            TypeLayout::of(size, align, LayoutKind::Union { tag, payload_offset: offsets[1] })
        }
        None => TypeLayout::too_large(),
    }
}

/// The layout of a type: a declared type's from its query, any other's here, since it follows from the key alone.
pub fn type_layout(db: Db<'_>, written: Type) -> Arc<TypeLayout> {
    match written.key(db) {
        TypeKey::Named(declaration) => declaration_layout(db, *declaration),
        TypeKey::Error => Arc::new(TypeLayout::of(0, 1, LayoutKind::Empty)),
        TypeKey::Scalar(scalar) => {
            let bytes = scalar.bits() / 8;
            Arc::new(TypeLayout::of(u64::from(bytes), bytes, LayoutKind::Scalar(*scalar)))
        }
        TypeKey::Pointer { .. } | TypeKey::Function { .. } => {
            Arc::new(TypeLayout::of(u64::from(POINTER_BYTES), POINTER_BYTES, LayoutKind::Pointer))
        }
        TypeKey::ListEnd | TypeKey::List { .. } => panic!("a list's id is no type"),
    }
}

/// The types a declared struct or union holds by value, `None` for a variant that carries nothing.
fn parts_of(kind: &SignatureKind) -> Vec<Option<Type>> {
    match kind {
        SignatureKind::Struct(fields) => fields.iter().map(|field| Some(field.field_type)).collect(),
        SignatureKind::Union(variants) => variants.iter().map(|variant| variant.payload).collect(),
        _ => Vec::new(),
    }
}

/// The most layouts a thread builds inside one another. Types that hold one another deeper are laid out from the
/// innermost, so no program's types need a stack of their depth.
const NESTED_BUILDS_MAX: u32 = 64;

thread_local! {
    /// The layouts this thread is building, each for the one before it. It decides how a layout is reached, never what
    /// it is.
    static NESTED_BUILDS: Cell<u32> = const { Cell::new(0) };
}

/// One layout's build counted in `NESTED_BUILDS` until it ends, a cancelled query's unwinding included.
struct NestedBuild;

impl NestedBuild {
    /// The build and how many are around it.
    fn enter() -> (Self, u32) {
        let around = NESTED_BUILDS.get();
        NESTED_BUILDS.set(around + 1);
        (Self, around)
    }
}

impl Drop for NestedBuild {
    fn drop(&mut self) {
        NESTED_BUILDS.set(NESTED_BUILDS.get() - 1);
    }
}

/// The declared types `declaration` holds by value, each once, those of one part after another.
pub(crate) fn declarations_held(db: Db<'_>, declaration: Declaration) -> Vec<Declaration> {
    let mut met = BTreeSet::new();
    let parts = parts_of(&declaration_signature(db, declaration).kind).into_iter().flatten();
    parts.filter_map(|part| part.as_named(db)).filter(|&part| met.insert(declaration_index(part))).collect()
}

/// Lays out what `declaration` holds at any depth, the innermost types first, so each finds its parts' layouts built.
fn layouts_held_build(db: Db<'_>, declaration: Declaration) {
    let mut met = BTreeSet::from([declaration_index(declaration)]);
    let mut open = vec![(declaration, declarations_held(db, declaration).into_iter())];
    while let Some((holder, parts)) = open.last_mut() {
        if let Some(part) = parts.next() {
            if met.insert(declaration_index(part)) {
                open.push((part, declarations_held(db, part).into_iter()));
            }
            continue;
        }
        if *holder != declaration {
            declaration_layout(db, *holder);
        }
        open.pop();
    }
}

/// `declaration_layout`'s body. A part without a size leaves the whole without one, a cycle's before a size's, so the
/// answer does not depend on the order of the parts.
pub(crate) fn declaration_layout_build(db: Db<'_>, declaration: Declaration) -> TypeLayout {
    let (_nested, around) = NestedBuild::enter();
    if around == NESTED_BUILDS_MAX {
        layouts_held_build(db, declaration);
    }
    let kind = &declaration_signature(db, declaration).kind;
    if matches!(kind, SignatureKind::Struct(_) | SignatureKind::Union(_))
        && crate::database::needs_too_long(db, declaration)
    {
        return TypeLayout::cyclic();
    }
    let layouts: Vec<Option<Arc<TypeLayout>>> =
        parts_of(kind).into_iter().map(|part| part.map(|part| type_layout(db, part))).collect();
    let holds = |wanted: &LayoutKind| layouts.iter().flatten().any(|layout| layout.kind == *wanted);
    if holds(&LayoutKind::Cyclic) {
        return TypeLayout::cyclic();
    }
    if holds(&LayoutKind::TooLarge) {
        return TypeLayout::too_large();
    }
    // A struct needs a value of every part, a union one of any variant: a variant that carries nothing is one.
    let is_never =
        |part: &Option<Arc<TypeLayout>>| part.as_ref().is_some_and(|layout| matches!(layout.kind, LayoutKind::Never));
    let without_value = match kind {
        SignatureKind::Struct(_) => layouts.iter().any(is_never),
        SignatureKind::Union(_) => layouts.iter().all(is_never),
        _ => false,
    };
    if without_value {
        return TypeLayout::of(0, 1, LayoutKind::Never);
    }
    let parts: Vec<(u64, u32)> =
        layouts.iter().map(|part| part.as_ref().map_or((0, 1), |layout| (layout.size, layout.align))).collect();
    match kind {
        SignatureKind::Struct(_) if parts.is_empty() => TypeLayout::of(0, 1, LayoutKind::Empty),
        SignatureKind::Struct(_) => match parts_place(parts) {
            Some((offsets, size, align)) => TypeLayout::of(size, align, LayoutKind::Struct { offsets }),
            None => TypeLayout::too_large(),
        },
        SignatureKind::Union(_) => union_place(&parts),
        _ => TypeLayout::of(0, 1, LayoutKind::Empty),
    }
}

/// Whether a declared type passes `SIZE_MAX` though every part it holds has a size: the one declaration that reports
/// it, R-330.
pub(crate) fn declaration_passes_size_max(db: Db<'_>, declaration: Declaration) -> bool {
    declaration_layout(db, declaration).kind == LayoutKind::TooLarge
        && parts_of(&declaration_signature(db, declaration).kind)
            .into_iter()
            .flatten()
            .all(|part| type_layout(db, part).kind != LayoutKind::TooLarge)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each struct beside the parts of its fields, as `repr(C)` lays it out.
    macro_rules! c_struct {
        ($($field:ident: $kind:ty),*) => {{
            #[repr(C)]
            struct Laid { $($field: $kind),* }
            let parts = [$((size_of::<$kind>() as u64, align_of::<$kind>() as u32)),*];
            let offsets = vec![$(std::mem::offset_of!(Laid, $field) as u64),*];
            (parts_place(parts), Some((offsets, size_of::<Laid>() as u64, align_of::<Laid>() as u32)))
        }};
    }

    #[test]
    fn a_struct_lies_as_c_lays_it() {
        for (ours, c) in [
            c_struct!(a: u8, b: u64, c: u16),
            c_struct!(a: u64, b: u8),
            c_struct!(a: u8, b: u8, c: u32, d: u8),
            c_struct!(a: u128, b: u8, c: [u16; 3]),
        ] {
            assert_eq!(ours, c);
        }
        assert_eq!(parts_place([]), Some((Vec::new(), 0, 1)));
    }

    #[test]
    fn parts_past_the_largest_size_have_no_layout() {
        assert_eq!(parts_place([(SIZE_MAX, 1)]), Some((vec![0], SIZE_MAX, 1)));
        for second in [(1, 1), (0, 8), (u64::MAX, 1)] {
            assert_eq!(parts_place([(SIZE_MAX, 1), second]), None, "{second:?}");
            assert_eq!(parts_place([(u64::MAX, 1), second]), None, "{second:?}");
        }
        assert_eq!(union_place(&[(SIZE_MAX, 1)]).kind, LayoutKind::TooLarge, "the tag takes the byte past it");
    }

    #[test]
    fn a_union_is_its_tag_then_one_area() {
        let layout = union_place(&[(0, 1), (3, 1), (8, 4)]);
        assert_eq!((layout.size, layout.align), (12, 4));
        assert_eq!(layout.kind, LayoutKind::Union { tag: Scalar::U8, payload_offset: 4 });
        let bare = union_place(&[(0, 1), (0, 1)]);
        assert_eq!((bare.size, bare.align), (1, 1));
    }

    #[test]
    fn the_tag_is_the_smallest_integer_that_numbers_the_variants() {
        assert_eq!([tag_of(1), tag_of(256)], [Scalar::U8; 2]);
        assert_eq!([tag_of(257), tag_of(65_536)], [Scalar::U16; 2]);
        assert_eq!(tag_of(65_537), Scalar::U32);
    }
}
