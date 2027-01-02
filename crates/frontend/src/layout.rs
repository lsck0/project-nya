//! `type_layout`, R-330: a type's size, alignment and the places of its parts, one answer for the lowering, the
//! interpreter and `meta.type_info`. A plain struct or a tuple lies in declaration order at natural alignment with C's
//! padding; a union is its tag, the smallest integer that numbers its variants, then one payload area at the largest
//! alignment of its payloads. The size of a pointer and the alignment of 8 bytes are the target's, R-012.

use std::cell::{Cell, OnceCell};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use harness::meter::{Owner, owner_enter};
use harness::target::Target;

use crate::check::{Db, EnumSignature, INSTANCE_DEPTH_MAX, Members, Type, TypeKey, TypeList, members_of};
use crate::database::{Instance, declaration_layout, instance_index, needs_too_long, target};
use crate::lang::{Lanes, Scalar};

/// The most bytes of stack slots a function has, R-330: what a signed 32-bit displacement reaches from the stack
/// pointer.
pub const FRAME_BYTES_MAX: u64 = i32::MAX as u64;

/// The most rows a function's deferred blocks lower to, all of their expansions together, R-056: each exit of a scope
/// lowers its deferred block once more, so nested ones multiply, and this bound ends that in a diagnostic.
pub const DEFER_ROWS_MAX: u64 = 1 << 18;

/// What a type's bytes hold. The members of a C union, R-227, are `Overlaid`, all at offset 0. `Niche` is a `?T` over a
/// type that declares a niche, R-330: its payload alone, whose first bytes, an integer of type `tag`, hold
/// `Type::niche`'s bits for `none`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LayoutKind {
    /// No bytes: the error type, a declaration in error, `void`.
    Empty,
    /// A type without a value, R-060: a union no variant of which can be built, or a struct holding such a type by value.
    Never,
    Scalar(Scalar),
    /// A pointer, or a `?*T`, whose `none` is the null address, R-254.
    Pointer,
    /// A function value, R-053: the address of its code at offset 0, and after it that of what a closure's code reads,
    /// null for any other's.
    Function,
    /// Each field's offset, in declaration order.
    Struct {
        offsets: Vec<u64>,
    },
    /// The tag at offset 0, numbering the variants in declaration order, and where every variant's payload lies.
    Union {
        tag: Scalar,
        payload_offset: u64,
    },
    Niche {
        tag: Scalar,
    },
    /// A vector, or a matrix as its columns one after another, R-045.
    Lanes(Lanes),
    Overlaid,
    /// `meta.storage`, its elements one after another from offset 0, R-277.
    Storage,
    /// A type that holds itself by value, R-198, which has no size.
    Cyclic,
    /// A type past `Target::type_bytes_max`, an array past `Target::array_count_max`, or a type that holds one by value.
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
/// they end past `size_max`.
pub fn parts_place(parts: impl IntoIterator<Item = (u64, u32)>, size_max: u64) -> Option<(Vec<u64>, u64, u32)> {
    let (mut end, mut align) = (0u64, 1u32);
    let mut offsets = Vec::new();
    for (part_size, part_align) in parts {
        let offset = end.checked_next_multiple_of(u64::from(part_align))?;
        end = offset.checked_add(part_size)?;
        align = align.max(part_align);
        offsets.push(offset);
    }
    let size = end.checked_next_multiple_of(u64::from(align)).filter(|&size| size <= size_max)?;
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
pub fn union_place(payloads: &[(u64, u32)], size_max: u64) -> TypeLayout {
    let tag = tag_of(payloads.len());
    let tag_bytes = tag.bits() / 8;
    let area_size = payloads.iter().map(|payload| payload.0).max().unwrap_or(0);
    let area_align = payloads.iter().map(|payload| payload.1).max().unwrap_or(1);
    match parts_place([(u64::from(tag_bytes), tag_bytes), (area_size, area_align)], size_max) {
        Some((offsets, size, align)) => {
            TypeLayout::of(size, align, LayoutKind::Union { tag, payload_offset: offsets[1] })
        }
        None => TypeLayout::too_large(),
    }
}

/// A C union of `members`, each a size and an alignment: as large as the largest at the largest alignment, C's rule.
fn overlaid_place(members: &[(u64, u32)], size_max: u64) -> TypeLayout {
    let largest = members.iter().map(|member| member.0).max().unwrap_or(0);
    let align = members.iter().map(|member| member.1).max().unwrap_or(1);
    match largest.checked_next_multiple_of(u64::from(align)).filter(|&size| size <= size_max) {
        Some(size) => TypeLayout::of(size, align, LayoutKind::Overlaid),
        None => TypeLayout::too_large(),
    }
}

/// The layout of a type: a declared type's from its query, any other's here, since it follows from the key alone.
pub fn type_layout(db: Db<'_>, written: Type) -> Arc<TypeLayout> {
    let _owner = owner_enter(Owner::Layout);
    type_layout_among(db, written, &mut BTreeMap::new())
}

thread_local! {
    /// The layouts of a pointer of 4 and of 8 bytes, and of each scalar in the order of `Scalar::ALL` with 8 bytes
    /// aligned to 4 and to 8, each made for a thread that asks for it, so that no two count their uses in one place.
    static POINTER_LAYOUTS: [OnceCell<Arc<TypeLayout>>; 2] = const { [const { OnceCell::new() }; 2] };
    static SCALAR_LAYOUTS: [[OnceCell<Arc<TypeLayout>>; Scalar::ALL.len()]; 2] =
        const { [const { [const { OnceCell::new() }; Scalar::ALL.len()] }; 2] };
}

/// The layouts of the types without a declaration that one is written over, by the type's index: one that holds another
/// twice at each level lays each out once.
type LayoutsWithin = BTreeMap<u32, Arc<TypeLayout>>;

fn type_layout_among(db: Db<'_>, written: Type, within: &mut LayoutsWithin) -> Arc<TypeLayout> {
    match written.key(db) {
        TypeKey::Named(declaration) => declaration_layout(db, Instance::of(db, *declaration)),
        TypeKey::Instance { declaration, arguments } => {
            // What holds it reports R-311's error.
            if is_too_deep(db, written) {
                return Arc::new(TypeLayout::too_large());
            }
            declaration_layout(db, arguments.instance_of(db, *declaration))
        }
        // One bit a slot, in whole `u64` words, R-277.
        TypeKey::Storage { element, count } if element.as_scalar() == Some(Scalar::B1) => {
            let word = scalar_layout(target(db), Scalar::U64);
            let bytes = array_count(db, *count).and_then(|count| count.div_ceil(64).checked_mul(word.size));
            let bytes = bytes.filter(|&bytes| bytes <= target(db).type_bytes_max());
            let layout = |bytes| TypeLayout::of(bytes, word.align, LayoutKind::Storage);
            Arc::new(bytes.map_or_else(TypeLayout::too_large, layout))
        }
        TypeKey::Storage { element, count } => {
            let element = type_layout_among(db, *element, within);
            let size_max = target(db).type_bytes_max();
            let size = array_count(db, *count).and_then(|count| element.size.checked_mul(count));
            let size = size.filter(|&size| size <= size_max);
            Arc::new(match (&element.kind, size) {
                (LayoutKind::Cyclic, _) => TypeLayout::cyclic(),
                (LayoutKind::TooLarge, _) | (_, None) => TypeLayout::too_large(),
                (_, Some(size)) => TypeLayout::of(size, element.align, LayoutKind::Storage),
            })
        }
        // A generic declaration's own types have no layout: its instances' have.
        TypeKey::Error | TypeKey::Parameter(_) | TypeKey::Value(_) | TypeKey::Member { .. } => {
            Arc::new(TypeLayout::of(0, 1, LayoutKind::Empty))
        }
        // A literal is its environment, a struct of what it captures, R-053.
        TypeKey::Tuple(_) | TypeKey::Union(_) | TypeKey::KnownFunction(_) => {
            if let Some(known) = within.get(&written.index()) {
                return Arc::clone(known);
            }
            Arc::new(members_layout(db, &members_of(db, written), within))
        }
        TypeKey::Scalar(scalar) => {
            let target = target(db);
            let kept = usize::from(target.align_of_8_bytes == 8);
            let layout = || Arc::new(scalar_layout(target, *scalar));
            SCALAR_LAYOUTS.with(|layouts| layouts[kept][*scalar as usize].get_or_init(layout).clone())
        }
        TypeKey::Lanes(lanes) => {
            let size = u64::from(lanes.bytes()) * u64::from(lanes.columns);
            Arc::new(TypeLayout::of(size, lanes.bytes(), LayoutKind::Lanes(*lanes)))
        }
        TypeKey::Pointer { .. } | TypeKey::CFunction(_) => {
            let target = target(db);
            let kept = usize::from(target.pointer_bytes() == 8);
            POINTER_LAYOUTS.with(|layouts| layouts[kept].get_or_init(|| Arc::new(pointer_layout(target))).clone())
        }
        TypeKey::Function { .. } => {
            let target = target(db);
            let size = u64::from(target.function_bytes());
            Arc::new(TypeLayout::of(size, target.pointer_bytes(), LayoutKind::Function))
        }
        TypeKey::ListEnd | TypeKey::List { .. } | TypeKey::Variant { .. } | TypeKey::VariantBare(_) => {
            panic!("a list's id is no type")
        }
    }
}

/// Whether a type is an instance in which type constructors nest deeper than instances may, R-311. It has no layout. A
/// `?*T` is a pointer, whose layout needs none of what it points to.
pub(crate) fn is_too_deep(db: Db<'_>, written: Type) -> bool {
    matches!(written.key(db), TypeKey::Instance { .. })
        && written.nests_constructors_past(db, INSTANCE_DEPTH_MAX)
        && !written.is_optional_pointer(db)
}

/// The first type nested too deep that a declared struct or union holds by value, which it reports.
pub(crate) fn deep_type_held(db: Db<'_>, instance: Instance) -> Option<Type> {
    if declaration_layout(db, instance).kind != LayoutKind::TooLarge {
        return None;
    }
    parts_of(&instance_members(db, instance)).into_iter().flatten().find_map(|part| deep_type_within(db, part))
}

/// The first type nested too deep that `written` is or holds by value. What a declaration without arguments holds, that
/// one reports.
pub(crate) fn deep_type_within(db: Db<'_>, written: Type) -> Option<Type> {
    let _owner = owner_enter(Owner::Layout);
    let mut met = BTreeSet::new();
    let mut within = LayoutsWithin::new();
    let mut open = vec![written];
    while let Some(part) = open.pop() {
        if is_too_deep(db, part) {
            return Some(part);
        }
        if !met.insert(part.index()) || type_layout_among(db, part, &mut within).kind != LayoutKind::TooLarge {
            continue;
        }
        if let TypeKey::Storage { element, .. } = *part.key(db) {
            open.push(element);
        } else if !matches!(part.key(db), TypeKey::Named(_)) {
            open.extend(parts_of(&members_of(db, part)).into_iter().rev().flatten());
        }
    }
    None
}

/// The types a declared struct or union holds by value, `None` for a variant that carries nothing and a field that has
/// no room.
fn parts_of(members: &Members) -> Vec<Option<Type>> {
    match members {
        Members::Fields(fields) | Members::Overlaid(fields) => {
            fields.iter().map(|field| field.has_room().then_some(field.field_type)).collect()
        }
        Members::Variants(variants) => variants.iter().map(|variant| variant.payload).collect(),
        Members::Values(_) | Members::Error | Members::None => Vec::new(),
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

/// The declared types a struct or a union holds by value, those of one part after another, each once: the part, what an
/// array holds, the parts of a tuple, what the variants of a union written in place carry and what a literal captures.
/// An instance nested past `INSTANCE_DEPTH_MAX`, which has no layout, is left out.
pub(crate) fn types_held(db: Db<'_>, written: Type) -> Vec<Type> {
    let mut declared = Vec::new();
    let mut met = BTreeSet::new();
    let mut open = parts_of(&members_of(db, written));
    open.reverse();
    while let Some(part) = open.pop() {
        let Some(part) = part.filter(|part| part.as_scalar().is_none() && met.insert(part.index())) else { continue };
        match part.key(db) {
            TypeKey::Storage { element, .. } => open.push(Some(*element)),
            TypeKey::Tuple(_) | TypeKey::Union(_) | TypeKey::KnownFunction(_) => {
                open.extend(parts_of(&members_of(db, part)).into_iter().rev());
            }
            _ => {
                if let Some((_, arguments)) = part.as_declared(db)
                    // One without arguments nests nothing.
                    && (arguments == TypeList::EMPTY || !is_too_deep(db, part))
                {
                    declared.push(part);
                }
            }
        }
    }
    declared
}

/// `types_held` of an instance as instances.
fn instances_held(db: Db<'_>, instance: Instance) -> Vec<Instance> {
    let held = types_held(db, Type::declared(db, instance.declaration(db), instance.arguments(db)));
    let declared = held.into_iter().filter_map(|held| held.as_declared(db));
    declared.map(|(declaration, arguments)| Instance::new(db, declaration, arguments.to_vec(db))).collect()
}

/// Lays out what `instance` holds at any depth, the innermost types first, so each finds its parts' layouts built.
fn layouts_held_build(db: Db<'_>, instance: Instance) {
    let mut met = BTreeSet::from([instance_index(instance)]);
    let mut open = vec![(instance, instances_held(db, instance).into_iter())];
    while let Some((holder, parts)) = open.last_mut() {
        if let Some(part) = parts.next() {
            if met.insert(instance_index(part)) {
                open.push((part, instances_held(db, part).into_iter()));
            }
            continue;
        }
        if *holder != instance {
            declaration_layout(db, *holder);
        }
        open.pop();
    }
}

fn instance_members(db: Db<'_>, instance: Instance) -> Members {
    members_of(db, Type::declared(db, instance.declaration(db), instance.arguments(db)))
}

/// `declaration_layout`'s body.
pub(crate) fn declaration_layout_build(db: Db<'_>, instance: Instance) -> TypeLayout {
    if Type::declared(db, instance.declaration(db), instance.arguments(db)).is_optional_pointer(db) {
        return pointer_layout(target(db));
    }
    let members = instance_members(db, instance);
    // Before what it holds is laid out, whose instances may have no end.
    if matches!(members, Members::Fields(_) | Members::Variants(_)) && needs_too_long(db, instance.declaration(db)) {
        return TypeLayout::cyclic();
    }
    let (_nested, around) = NestedBuild::enter();
    if around == NESTED_BUILDS_MAX {
        layouts_held_build(db, instance);
    }
    let written = Type::declared(db, instance.declaration(db), instance.arguments(db));
    if let Some(base) = written.distinct_base(db) {
        return TypeLayout::clone(&type_layout(db, base));
    }
    if let Some(layout) = niche_layout(db, written) {
        return layout;
    }
    members_layout(db, &members, &mut BTreeMap::new())
}

/// The count of a storage, `None` past the most values an array has.
fn array_count(db: Db<'_>, count: Type) -> Option<u64> {
    Some(count.as_value(db).unwrap_or(0)).filter(|&count| count <= target(db).array_count_max())
}

/// The layout of a `?T` over a type that declares a niche, `None` for any other type.
fn niche_layout(db: Db<'_>, written: Type) -> Option<TypeLayout> {
    let payload = written.optional_payload(db)?;
    let niche = payload.niche(db)?;
    let mut layout = TypeLayout::clone(&type_layout(db, payload));
    if !matches!(layout.kind, LayoutKind::Never | LayoutKind::Cyclic | LayoutKind::TooLarge) {
        layout.kind = LayoutKind::Niche { tag: niche.scalar };
    }
    Some(layout)
}

fn scalar_layout(target: &Target, scalar: Scalar) -> TypeLayout {
    let bytes = scalar.bytes();
    let align = if bytes == 8 { target.align_of_8_bytes } else { bytes };
    TypeLayout::of(u64::from(bytes), align, LayoutKind::Scalar(scalar))
}

fn pointer_layout(target: &Target) -> TypeLayout {
    let bytes = target.pointer_bytes();
    TypeLayout::of(u64::from(bytes), bytes, LayoutKind::Pointer)
}

/// The layout of a struct, a union or a tuple, which lies as a struct does. A part without a size leaves the whole
/// without one, a cycle's before a size's, so the answer does not depend on the order of the parts.
fn members_layout(db: Db<'_>, members: &Members, within: &mut LayoutsWithin) -> TypeLayout {
    // `b1` fields pack into the bits of one integer, R-239.
    if parts_of(members).into_iter().flatten().any(|part| part.as_scalar() == Some(Scalar::B1)) {
        harness::not_supported("P6");
    }
    let mut layout_of = |part: Type| {
        let layout = type_layout_among(db, part, within);
        if matches!(part.key(db), TypeKey::Tuple(_) | TypeKey::Union(_) | TypeKey::KnownFunction(_)) {
            within.insert(part.index(), Arc::clone(&layout));
        }
        layout
    };
    let layouts: Vec<Option<Arc<TypeLayout>>> =
        parts_of(members).into_iter().map(|part| part.map(&mut layout_of)).collect();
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
    let without_value = match members {
        Members::Fields(_) | Members::Overlaid(_) => layouts.iter().any(is_never),
        Members::Variants(_) => layouts.iter().all(is_never),
        _ => false,
    };
    if without_value {
        return TypeLayout::of(0, 1, LayoutKind::Never);
    }
    let parts: Vec<(u64, u32)> =
        layouts.iter().map(|part| part.as_ref().map_or((0, 1), |layout| (layout.size, layout.align))).collect();
    let size_max = target(db).type_bytes_max();
    match members {
        Members::Fields(_) if parts.is_empty() => TypeLayout::of(0, 1, LayoutKind::Empty),
        Members::Fields(_) => match parts_place(parts, size_max) {
            Some((offsets, size, align)) => TypeLayout::of(size, align, LayoutKind::Struct { offsets }),
            None => TypeLayout::too_large(),
        },
        Members::Variants(_) => union_place(&parts, size_max),
        // A closed enum that names no value has none.
        Members::Values(signature) if signature.values.is_empty() && !signature.open => {
            TypeLayout::of(0, 1, LayoutKind::Never)
        }
        Members::Values(EnumSignature { backing, .. }) => scalar_layout(target(db), *backing),
        Members::Overlaid(_) => overlaid_place(&parts, size_max),
        Members::Error | Members::None => TypeLayout::of(0, 1, LayoutKind::Empty),
    }
}

/// Whether a declared type passes `Target::type_bytes_max` though no declaration it holds by value does: the one that
/// reports it, R-330.
pub(crate) fn declaration_passes_size_max(db: Db<'_>, instance: Instance) -> bool {
    declaration_layout(db, instance).kind == LayoutKind::TooLarge
        && parts_of(&instance_members(db, instance))
            .into_iter()
            .flatten()
            .all(|part| type_layout(db, part).kind != LayoutKind::TooLarge || type_passes_size_max(db, part))
}

/// Whether a type has no layout, since it passes `Target::type_bytes_max` or nests too deep, and no declaration reports
/// it: an instance, a tuple, a union written in place or a storage, which whatever names it first reports. An instance
/// of a type constructor that passes over any argument is the constructor's own error.
pub(crate) fn type_passes_size_max(db: Db<'_>, written: Type) -> bool {
    if written.as_scalar().is_some() {
        return false;
    }
    match written.key(db) {
        TypeKey::Instance { .. } => return is_too_deep(db, written) || instance_passes_size_max(db, written),
        TypeKey::Tuple(_) | TypeKey::Union(_) => {}
        TypeKey::Storage { element, count } => {
            if let Some(scalar) = element.as_scalar().filter(|&scalar| scalar != Scalar::B1) {
                let bytes = u64::from(scalar.bytes()).checked_mul(count.as_value(db).unwrap_or(0));
                return bytes.is_none_or(|bytes| bytes > target(db).type_bytes_max());
            }
        }
        _ => return false,
    }
    let _owner = owner_enter(Owner::Layout);
    let mut within = LayoutsWithin::new();
    if type_layout_among(db, written, &mut within).kind != LayoutKind::TooLarge {
        return false;
    }
    let mut met = BTreeSet::new();
    let mut open = vec![written];
    while let Some(part) = open.pop() {
        if !met.insert(part.index()) || type_layout_among(db, part, &mut within).kind != LayoutKind::TooLarge {
            continue;
        }
        if let TypeKey::Storage { element, .. } = *part.key(db) {
            open.push(element);
        } else if matches!(part.key(db), TypeKey::Tuple(_) | TypeKey::Union(_)) {
            open.extend(parts_of(&members_of(db, part)).into_iter().flatten());
        } else if !is_too_deep(db, part) && !instance_passes_size_max(db, part) {
            return false;
        }
    }
    true
}

fn instance_passes_size_max(db: Db<'_>, written: Type) -> bool {
    let TypeKey::Instance { declaration, arguments } = written.key(db) else { return false };
    declaration_passes_size_max(db, arguments.instance_of(db, *declaration))
        && declaration_layout(db, Instance::of(db, *declaration)).kind != LayoutKind::TooLarge
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE_MAX: u64 = (1 << 61) - 1;

    /// Each struct beside the parts of its fields, as `repr(C)` lays it out.
    macro_rules! c_struct {
        ($($field:ident: $kind:ty),*) => {{
            #[repr(C)]
            struct Laid { $($field: $kind),* }
            let parts = [$((size_of::<$kind>() as u64, align_of::<$kind>() as u32)),*];
            let offsets = vec![$(std::mem::offset_of!(Laid, $field) as u64),*];
            (parts_place(parts, SIZE_MAX), Some((offsets, size_of::<Laid>() as u64, align_of::<Laid>() as u32)))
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
        assert_eq!(parts_place([], SIZE_MAX), Some((Vec::new(), 0, 1)));
    }

    #[test]
    fn parts_past_the_largest_size_have_no_layout() {
        assert_eq!(parts_place([(SIZE_MAX, 1)], SIZE_MAX), Some((vec![0], SIZE_MAX, 1)));
        for second in [(1, 1), (0, 8), (u64::MAX, 1)] {
            assert_eq!(parts_place([(SIZE_MAX, 1), second], SIZE_MAX), None, "{second:?}");
            assert_eq!(parts_place([(u64::MAX, 1), second], SIZE_MAX), None, "{second:?}");
        }
        assert_eq!(
            union_place(&[(SIZE_MAX, 1)], SIZE_MAX).kind,
            LayoutKind::TooLarge,
            "the tag takes the byte past it"
        );
    }

    #[test]
    fn a_union_is_its_tag_then_one_area() {
        let layout = union_place(&[(0, 1), (3, 1), (8, 4)], SIZE_MAX);
        assert_eq!((layout.size, layout.align), (12, 4));
        assert_eq!(layout.kind, LayoutKind::Union { tag: Scalar::U8, payload_offset: 4 });
        let bare = union_place(&[(0, 1), (0, 1)], SIZE_MAX);
        assert_eq!((bare.size, bare.align), (1, 1));
    }

    #[test]
    fn the_tag_is_the_smallest_integer_that_numbers_the_variants() {
        assert_eq!([tag_of(1), tag_of(256)], [Scalar::U8; 2]);
        assert_eq!([tag_of(257), tag_of(65_536)], [Scalar::U16; 2]);
        assert_eq!(tag_of(65_537), Scalar::U32);
    }
}
