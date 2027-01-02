//! `@shader` entries, R-090 to R-093, R-406. Three queries of an entry run through here.
//!
//! Its signature, as `signatures.rs` reads it:
//!
//! 1. `parameter_mark_take` and `result_mark_take` lift the `@gpu` mark off each parameter and off the result;
//!    `gpu_mark_resolve` finds the mark its name stands for, as any name of `std/gpu` is found.
//! 2. `shader_signature_make` keeps the stage and the marks.
//! 3. `entry_rules_check` holds the types against what the stage takes and gives.
//!
//! Its diagnostics, `shader_diagnostics_build`, over checked functions:
//!
//! 1. `EntryCallGraph::collect` lists the functions the entry reaches.
//! 2. `forbidden_calls_find`, `recursion_find`, `forbidden_expressions_find` and, over `types_held`,
//!    `wide_scalars_find` look in each for what no shader may hold.
//! 3. `violation_diagnostic` writes the error at the entry, with the calls that lead there.
//!
//! Its SPIR-V, `shader_code_build`, which `spirv_check` makes the value of `gpu.spirv`:
//!
//! 1. `shader_input_build` gives what the back end lowers, the entry and all it reaches.
//! 2. The `ShaderCompiler` of the database gives the bytes, or the rule that the shader breaks.
//! 3. `refusal_diagnostic` writes that rule's error at the entry, to which `spirv_check` adds its call. Each body that
//!    calls holds the error, and `Database::file_check_by` reports it once, R-142.
//!
//! `ShaderPlaces::from_input` finds where a shader's functions stand in their files, for a module that names its lines.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use super::generics::{Members, instance_function, members_of};
use super::names::{Found, PathName, path_names};
use super::signatures::{FieldSignature, FunctionSignature, SignatureReader};
use super::{
    BodyChecker, CheckedBody, Db, Expression, Implementation, Mark, Place, ShaderInput, Target, Type, TypeKey,
    declaration_name_span, layout, mark_read, shader_input_build, token_span_from, type_name,
};
use crate::database::{
    self as queries, Declaration, Instance, ShaderCompiler, SourceFile, declaration_name, name_text,
};
use crate::diagnostic::{Code, Diagnostic, LineIndex, Span};
use crate::lang::{self, Lanes, Scalar};
use crate::precedence::FoldRef;
use crate::syntax::{NodeIndex, NodeKind};

/// The file of `scope "std/gpu"`, whose marks the compiler owns, R-092.
const GPU_FILE: &str = "gpu.nl";
/// The slots of one kind SDL binds in a stage, R-406.
const UNIFORM_SLOTS: u32 = 4;
const SAMPLER_SLOTS: u32 = 16;
/// How many types `types_held` lists for one function: a type whose pointers lead to ever new instances ends.
const TYPES_HELD_MAX: usize = 4096;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ShaderStage {
    Vertex,
    Fragment,
    Compute,
}

impl ShaderStage {
    pub(super) fn from_name(name: &str) -> Option<Self> {
        [Self::Vertex, Self::Fragment, Self::Compute].into_iter().find(|stage| stage.to_string() == name)
    }
}

impl fmt::Display for ShaderStage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Vertex => "vertex",
            Self::Fragment => "fragment",
            Self::Compute => "compute",
        })
    }
}

/// A mark's name in `std/gpu`, a member of its scope beside the declarations.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum GpuMark {
    Position,
    Target,
    Uniform,
    Storage,
    Sampler,
    Texture,
    Workgroup,
    Invocation,
    LocalInvocation,
    Shared,
    VertexIndex,
    InstanceIndex,
    Layout,
}

const GPU_MARKS: &[(&str, GpuMark)] = &[
    ("position", GpuMark::Position),
    ("target", GpuMark::Target),
    ("uniform", GpuMark::Uniform),
    ("storage", GpuMark::Storage),
    ("sampler", GpuMark::Sampler),
    ("texture", GpuMark::Texture),
    ("workgroup", GpuMark::Workgroup),
    ("invocation", GpuMark::Invocation),
    ("local_invocation", GpuMark::LocalInvocation),
    ("shared", GpuMark::Shared),
    ("vertex_index", GpuMark::VertexIndex),
    ("instance_index", GpuMark::InstanceIndex),
    ("layout", GpuMark::Layout),
];

impl GpuMark {
    /// The mark `name` of a file's scope, `None` in every file but `std/gpu.nl`.
    pub(super) fn find(db: Db<'_>, file: SourceFile, name: &str) -> Option<Self> {
        if *file.path(db) != layout(db).library.std_file(GPU_FILE) {
            return None;
        }
        GPU_MARKS.iter().find(|(known, _)| *known == name).map(|(_, mark)| *mark)
    }
}

/// What a mark says of a parameter or the result of an entry, or of a field of one, its slot or target read.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ShaderMark {
    Position,
    Target(u32),
    Uniform(u32),
    Sampler(u32),
    VertexIndex,
    InstanceIndex,
}
const _: () = assert!(size_of::<ShaderMark>() == 8);

impl fmt::Display for ShaderMark {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Position => write!(formatter, "@gpu.position"),
            Self::Target(target) => write!(formatter, "@gpu.target({target})"),
            Self::Uniform(slot) => write!(formatter, "@gpu.uniform({slot})"),
            Self::Sampler(slot) => write!(formatter, "@gpu.sampler({slot})"),
            Self::VertexIndex => write!(formatter, "@gpu.vertex_index"),
            Self::InstanceIndex => write!(formatter, "@gpu.instance_index"),
        }
    }
}

/// An entry's stage and the marks of its parameters, in order, and of its result.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShaderSignature {
    pub stage: ShaderStage,
    pub parameters: Vec<Option<ShaderMark>>,
    pub result: Option<ShaderMark>,
}

/// A mark and where it stands.
#[derive(Clone, Copy)]
pub(super) struct PlacedMark {
    pub(super) mark: ShaderMark,
    span: Span,
}

/// A parameter or a result of a function: where it stands, and the `@gpu` mark before it.
#[derive(Clone, Copy)]
struct MarkedValue {
    span: Span,
    mark: Option<PlacedMark>,
}
const _: () = assert!(size_of::<MarkedValue>() == 32);

/// The parameters, in order, and the written result of the function read last.
#[derive(Default)]
pub(super) struct FunctionMarks {
    parameters: Vec<MarkedValue>,
    result: Option<MarkedValue>,
    /// Whether a mark among them was reported, after which what the others lack says nothing.
    has_errors: bool,
}

/// A parameter, a result or a field apart from its `@gpu` mark.
pub(super) struct MarkedNode {
    pub(super) node: NodeIndex,
    pub(super) mark: Option<PlacedMark>,
}

/// What travels from the vertex buffers, between the stages and into the targets, R-092: a field of a stage's struct,
/// or the one scalar or vector it is.
struct StageField {
    name: String,
    field_type: Type,
    mark: Option<ShaderMark>,
}
const _: () = assert!(size_of::<StageField>() == 40);

/// The slot a mark names, and where.
struct PlacedSlot {
    slot: u32,
    span: Span,
}
const _: () = assert!(size_of::<PlacedSlot>() == 16);

// ----------------------------------------------------------------------------------------------- reading the marks

impl SignatureReader<'_> {
    pub(super) fn parameter_mark_take(&mut self, parameter: NodeIndex, marks: &mut FunctionMarks) -> NodeIndex {
        let span = self.view.span(parameter);
        let errors_before = self.diagnostics.len();
        let marked = self.marks_split(parameter);
        marks.has_errors |= self.diagnostics.len() > errors_before;
        marks.parameters.push(MarkedValue { span, mark: marked.mark });
        marked.node
    }

    pub(super) fn result_mark_take(&mut self, result: NodeIndex, marks: &mut FunctionMarks) -> NodeIndex {
        let span = self.view.span(result);
        let errors_before = self.diagnostics.len();
        let marked = self.marks_split(result);
        marks.has_errors |= self.diagnostics.len() > errors_before;
        marks.result = Some(MarkedValue { span, mark: marked.mark });
        marked.node
    }

    /// A parameter, a result or a field without its marks, of which one may be `std/gpu`'s.
    pub(super) fn marks_split(&mut self, node: NodeIndex) -> MarkedNode {
        if self.view.kind(node) != NodeKind::Annotated {
            return MarkedNode { node, mark: None };
        }
        let annotations = self.view.slot(node, 0).map(|list| self.view.children(list)).unwrap_or_default();
        let mut first = None;
        for annotation in annotations {
            // A tag is a constant that the declaration holds, R-073.
            if self.view.kind(annotation) != NodeKind::Mark {
                continue;
            }
            let Some(written) = mark_read(&self.view, annotation) else { continue };
            let Some(mark) = self.shader_mark_read(&written) else { continue };
            let span = self.view.span(annotation);
            if first.is_some() {
                self.mark_error("one `@gpu` mark stands here at most", span, "a second mark");
                continue;
            }
            first = Some(PlacedMark { mark, span });
        }
        MarkedNode { node: self.view.slot(node, 1).unwrap_or(node), mark: first }
    }

    fn mark_error(&mut self, message: impl Into<String>, span: Span, label: &str) {
        self.error(Code::MarkInvalid, message.into(), span, label);
    }

    /// The mark of `std/gpu` that a mark's path names, `None` once its error is reported.
    pub(super) fn gpu_mark_resolve(&mut self, written: &Mark) -> Option<GpuMark> {
        if let Some(phase) = lang::later_mark_phase(written.name) {
            harness::not_supported(phase);
        }
        let unknown = format!("no mark is named `@{}`", written.name);
        let Some(names) = written.path.and_then(|path| path_names(&self.view, path)) else {
            self.mark_error(unknown, self.view.token_span(written.node), "unknown mark");
            return None;
        };
        let PathName { text: name, span: name_span } = names[names.len() - 1];
        let found = self.path_find(&names, "mark")?;
        if let Found::Mark(mark) = found {
            return Some(mark);
        }
        if let Some(error) = found.missing(self.db, "mark", name, name_span) {
            self.diagnostics.push(error);
        } else if found != (Found::Nothing { silent: true }) {
            self.mark_error(unknown, name_span, "names no mark");
        }
        None
    }

    fn shader_mark_read(&mut self, written: &Mark) -> Option<ShaderMark> {
        match self.gpu_mark_resolve(written)? {
            GpuMark::Position => self.mark_without_argument(written, ShaderMark::Position),
            GpuMark::VertexIndex => self.mark_without_argument(written, ShaderMark::VertexIndex),
            GpuMark::InstanceIndex => self.mark_without_argument(written, ShaderMark::InstanceIndex),
            GpuMark::Target => self.mark_slot_read(written).map(ShaderMark::Target),
            GpuMark::Uniform => self.mark_slot_read(written).map(ShaderMark::Uniform),
            GpuMark::Sampler => self.mark_slot_read(written).map(ShaderMark::Sampler),
            GpuMark::Storage | GpuMark::Texture | GpuMark::Invocation | GpuMark::LocalInvocation | GpuMark::Shared => {
                harness::not_supported("P10")
            }
            GpuMark::Workgroup | GpuMark::Layout => {
                let message = format!("`@{}` stands before a declaration", written.name);
                self.mark_error(message, self.view.token_span(written.node), "misplaced");
                None
            }
        }
    }

    fn mark_without_argument(&mut self, written: &Mark, mark: ShaderMark) -> Option<ShaderMark> {
        if written.arguments.is_empty() {
            return Some(mark);
        }
        let message = format!("`@{}` takes no argument", written.name);
        self.mark_error(message, self.view.token_span(written.node), "given one");
        None
    }

    /// The one number a mark takes, a slot of SDL's bind calls or a target of the pass.
    fn mark_slot_read(&mut self, written: &Mark) -> Option<u32> {
        let [argument] = written.arguments[..] else {
            let message = format!("`@{0}` takes one number, `@{0}(0)`", written.name);
            self.mark_error(message, self.view.token_span(written.node), "no slot");
            return None;
        };
        let number = self.value_read(argument).as_value(self.db)?;
        let slot = u32::try_from(number).ok();
        if slot.is_none() {
            let message = format!("{number} is past every slot a stage has");
            self.mark_error(message, self.view.span(argument), "no such slot");
        }
        slot
    }
}

// ------------------------------------------------------------------------------------------------- an entry's rules

impl SignatureReader<'_> {
    /// The errors of `@gpu` marks on a function that is no entry.
    pub(super) fn marks_outside_entry_report(&mut self, marks: &FunctionMarks) {
        for value in marks.parameters.iter().chain(&marks.result) {
            let Some(placed) = value.mark else { continue };
            let message = format!("`{}` stands on a parameter or the result of a `@shader` entry alone", placed.mark);
            self.mark_error(message, placed.span, "no entry");
        }
    }

    pub(super) fn shader_signature_make(stage: ShaderStage, marks: &FunctionMarks) -> ShaderSignature {
        let mark_of = |value: &MarkedValue| value.mark.map(|placed| placed.mark);
        ShaderSignature {
            stage,
            parameters: marks.parameters.iter().map(mark_of).collect(),
            result: marks.result.as_ref().and_then(mark_of),
        }
    }

    /// Reports what of an entry's signature its stage does not take or give. Its `@shader` stands at `stage_span`.
    pub(super) fn entry_rules_check(
        &mut self,
        stage: ShaderStage,
        stage_span: Span,
        function: &FunctionSignature,
        marks: &FunctionMarks,
    ) {
        if stage == ShaderStage::Compute {
            harness::not_supported("P10");
        }
        if marks.has_errors {
            return;
        }
        let mut has_input = false;
        for (&written, parameter) in function.parameters.iter().zip(&marks.parameters) {
            if let Some(placed) = parameter.mark {
                self.bound_parameter_check(stage, written, placed);
                continue;
            }
            if has_input {
                let message = format!("a {stage} entry takes one input, a struct of what it reads");
                self.mark_error(message, parameter.span, "a second one");
                continue;
            }
            has_input = true;
            self.input_check(stage, written, parameter.span);
        }
        self.slots_check(marks);
        if let Some(result) = marks.result {
            self.result_check(stage, function.result, result);
        } else if stage == ShaderStage::Vertex {
            let message = "a vertex entry gives a `@gpu.position`, and this one gives nothing";
            self.mark_error(message, stage_span, "no position");
        }
    }

    fn bound_parameter_check(&mut self, stage: ShaderStage, written: Type, placed: PlacedMark) {
        let mark = placed.mark;
        let expected = match mark {
            ShaderMark::VertexIndex | ShaderMark::InstanceIndex => {
                if stage != ShaderStage::Vertex {
                    let message = format!("`{mark}` stands in a vertex entry, not in a {stage} one");
                    return self.mark_error(message, placed.span, "another stage");
                }
                (written != Type::scalar(Scalar::U32)).then_some("a `u32`")
            }
            ShaderMark::Uniform(_) => {
                let is_reading_pointer = matches!(written.pointee(self.db), Some((_, false)));
                (!is_reading_pointer).then_some("a pointer to what is bound, `*T`")
            }
            ShaderMark::Sampler(_) => {
                let is_texture = texture_of(self.db, written).is_some();
                (!is_texture).then_some("a `gpu.Texture2D` or `gpu.Texture3D` of `f32` or `f32x4`")
            }
            ShaderMark::Position | ShaderMark::Target(_) => {
                let message = format!("`{mark}` stands on a field or on a result, not on a parameter");
                return self.mark_error(message, placed.span, "misplaced");
            }
        };
        let Some(expected) = expected.filter(|_| !written.is_error()) else { return };
        let message = format!("`{mark}` marks {expected}, not a `{}`", type_name(self.db, written));
        self.mark_error(message, placed.span, "of another type");
    }

    fn slots_check(&mut self, marks: &FunctionMarks) {
        let mut uniforms = Vec::new();
        let mut samplers = Vec::new();
        let mut counters: Vec<ShaderMark> = Vec::new();
        for placed in marks.parameters.iter().filter_map(|parameter| parameter.mark) {
            let span = placed.span;
            match placed.mark {
                ShaderMark::Uniform(slot) => uniforms.push(PlacedSlot { slot, span }),
                ShaderMark::Sampler(slot) => samplers.push(PlacedSlot { slot, span }),
                counter @ (ShaderMark::VertexIndex | ShaderMark::InstanceIndex) => {
                    if counters.contains(&counter) {
                        self.mark_error(format!("`{counter}` stands twice in one entry"), span, "again");
                    }
                    counters.push(counter);
                }
                ShaderMark::Position | ShaderMark::Target(_) => {}
            }
        }
        self.kind_slots_check("uniform", UNIFORM_SLOTS, uniforms);
        self.kind_slots_check("sampler", SAMPLER_SLOTS, samplers);
    }

    /// The slots of one kind count from 0 without a gap or a repeat, as many as SDL binds, R-092, R-406.
    fn kind_slots_check(&mut self, kind: &str, slot_count_max: u32, mut slots: Vec<PlacedSlot>) {
        slots.sort_by_key(|placed| (placed.slot, placed.span.start));
        let mut next = 0;
        for PlacedSlot { slot, span } in slots {
            let mark = format!("`@gpu.{kind}({slot})`");
            if slot >= slot_count_max {
                let message = format!("{mark} is past the {slot_count_max} slots SDL binds in a stage");
                self.mark_error(message, span, "one too many");
            } else if slot < next {
                self.mark_error(format!("{mark} is taken twice in this entry"), span, "again");
            } else if slot > next {
                let message = format!("{mark} leaves a gap: no parameter is bound to slot {next}");
                self.mark_error(message, span, "after a gap");
            }
            next = next.max(slot.saturating_add(1));
        }
    }

    /// The one input of a stage: what a vertex buffer holds, or what the vertex stage gave.
    fn input_check(&mut self, stage: ShaderStage, written: Type, span: Span) {
        let Some(fields) = self.stage_fields_read(written, span) else { return };
        for field in fields {
            let Some(mark) = field.mark else { continue };
            if stage == ShaderStage::Fragment && mark == ShaderMark::Position {
                self.position_check(&field, span);
                continue;
            }
            let message = format!("`{}` is `{mark}`, which the input of a {stage} entry has not", field.name);
            self.mark_error(message, span, "this input");
        }
    }

    /// What a stage gives: a vertex entry its position, a fragment entry the colour of each target it writes.
    fn result_check(&mut self, stage: ShaderStage, written: Type, result: MarkedValue) {
        let Some(mut fields) = self.stage_fields_read(written, result.span) else { return };
        if let Some(placed) = result.mark {
            let [whole] = &mut fields[..] else {
                let message = format!("`{}` marks a scalar or a vector, not a struct", placed.mark);
                return self.mark_error(message, placed.span, "of another type");
            };
            whole.mark = Some(placed.mark);
        }
        match stage {
            ShaderStage::Vertex => self.vertex_result_check(&fields, result.span),
            ShaderStage::Fragment => self.fragment_result_check(&fields, result.span),
            ShaderStage::Compute => {}
        }
    }

    fn vertex_result_check(&mut self, fields: &[StageField], span: Span) {
        let mut position_count = 0;
        let mut has_other_mark = false;
        for field in fields {
            match field.mark {
                None => {}
                Some(ShaderMark::Position) => {
                    position_count += 1;
                    self.position_check(field, span);
                }
                Some(mark) => {
                    has_other_mark = true;
                    let message = format!("`{}` is `{mark}`, which the result of a vertex entry has not", field.name);
                    self.mark_error(message, span, "this result");
                }
            }
        }
        if position_count != 1 && !has_other_mark {
            let message = format!("a vertex entry gives one `@gpu.position`, and this one gives {position_count}");
            self.mark_error(message, span, "this result");
        }
    }

    fn fragment_result_check(&mut self, fields: &[StageField], span: Span) {
        let mut targets: Vec<u32> = Vec::new();
        for field in fields {
            let name = &field.name;
            let message = match field.mark {
                Some(ShaderMark::Target(target)) => {
                    let is_repeated = targets.contains(&target);
                    targets.push(target);
                    if !is_repeated {
                        continue;
                    }
                    format!("two results are `@gpu.target({target})`")
                }
                Some(mark) => format!("`{name}` is `{mark}`, which the result of a fragment entry has not"),
                None => format!("`{name}` has no `@gpu.target(n)`, which says where a fragment entry's result goes"),
            };
            self.mark_error(message, span, "this result");
        }
    }

    fn position_check(&mut self, field: &StageField, span: Span) {
        if field.field_type.is_error() || is_f32x4(self.db, field.field_type) {
            return;
        }
        self.mark_error(format!("`@gpu.position` marks an `f32x4`, and `{}` is none", field.name), span, "this type");
    }

    /// The fields of a stage's input or result, `None` once a type of which something cannot travel is reported.
    fn stage_fields_read(&mut self, written: Type, span: Span) -> Option<Vec<StageField>> {
        if written.is_error() || self.is_reported(written) {
            return None;
        }
        if self.is_stage_value(written) {
            return Some(vec![StageField { name: "the value".to_owned(), field_type: written, mark: None }]);
        }
        let mut refused = type_name(self.db, written);
        let members = members_of(self.db, written);
        // The parts of a tuple have no names by which one stage finds what the other gave.
        if written.as_tuple(self.db).is_none()
            && let Members::Fields(fields) = &members
        {
            match fields.iter().find(|field| !field.field_type.is_error() && !self.is_stage_value(field.field_type)) {
                Some(field) => {
                    let field_name = name_text(self.db, field.name);
                    refused =
                        format!("{refused}`, whose `{field_name}` is a `{}", type_name(self.db, field.field_type));
                }
                None if fields.is_empty() => {}
                None => {
                    let stage_field = |field: &FieldSignature| StageField {
                        name: name_text(self.db, field.name).to_owned(),
                        field_type: field.field_type,
                        mark: field.mark,
                    };
                    return Some(fields.iter().map(stage_field).collect());
                }
            }
        }
        let message = format!(
            "a stage takes and gives scalars and vectors of `f32`, `u32` and `s32`, or a struct of them, not `{refused}`"
        );
        self.mark_error(message, span, "this type");
        None
    }

    /// Whether the declaration of a struct has errors of its own, a misspelt mark of a field among them.
    fn is_reported(&self, written: Type) -> bool {
        let Some((declaration, _)) = written.as_declared(self.db) else { return false };
        !queries::declaration_signature(self.db, declaration).diagnostics.is_empty()
    }

    /// Whether a type is a scalar or vector of 32-bit lanes, which travels between the stages.
    fn is_stage_value(&self, written: Type) -> bool {
        let is_32_bit = |scalar: Scalar| matches!(scalar, Scalar::F32 | Scalar::U32 | Scalar::S32);
        if let Some(lanes) = written.as_lanes(self.db) {
            return !lanes.is_matrix() && lanes.count <= 4 && is_32_bit(lanes.lane);
        }
        written.as_scalar().is_some_and(is_32_bit)
    }
}

fn is_f32x4(db: Db<'_>, written: Type) -> bool {
    written.as_lanes(db) == Some(Lanes::vector(Scalar::F32, 4))
}

/// A `gpu.Texture2D(T)` or `gpu.Texture3D(T)` that a sampler reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SampledTexture {
    pub texel: Type,
    pub is_volume: bool,
}

pub fn texture_of(db: Db<'_>, written: Type) -> Option<SampledTexture> {
    let (declaration, arguments) = written.as_declared(db)?;
    if *declaration.file(db).path(db) != layout(db).library.std_file(GPU_FILE) {
        return None;
    }
    let is_volume = match declaration_name(db, declaration) {
        "Texture2D" => false,
        "Texture3D" => true,
        _ => return None,
    };
    let texel = arguments.types(db).next()?;
    let is_sampled = texel == Type::scalar(Scalar::F32) || is_f32x4(db, texel);
    is_sampled.then_some(SampledTexture { texel, is_volume })
}

// ------------------------------------------------------------------------------------------ the code an entry reaches

/// A call by its caller's index in `EntryCallGraph::functions` and its byte in that function's copy.
#[derive(Clone, Copy)]
struct CallSite {
    caller: usize,
    offset: u32,
}

/// A function the entry reaches, and the call that reached it first, `None` for the entry.
struct ReachedFunction {
    instance: Instance,
    called_at: Option<CallSite>,
    /// The functions it calls that a shader may, each once, by their indices in `EntryCallGraph::functions`.
    calls: Vec<usize>,
}
const _: () = assert!(size_of::<ReachedFunction>() == 56);

/// What no shader may hold, R-091, and the construct that is it.
#[derive(Clone, PartialEq, Eq)]
struct Violation {
    rule: String,
    construct: String,
}
const _: () = assert!(size_of::<Violation>() == 48);

impl Violation {
    fn new(rule: &str, construct: &str) -> Self {
        Self { rule: rule.to_owned(), construct: construct.to_owned() }
    }
}

/// The functions an entry reaches, each once, the entry first.
struct EntryCallGraph<'graph> {
    db: Db<'graph>,
    entry: Declaration,
    functions: Vec<ReachedFunction>,
}

/// `shader_diagnostics`' body: what the code an entry reaches does that no shader may, R-091, each an error at the
/// entry's name with the calls that lead there. A construct that several functions hold is one error, at the first.
pub(crate) fn shader_diagnostics_build(db: Db<'_>, entry: Declaration) -> Vec<Diagnostic> {
    let graph = EntryCallGraph::collect(db, entry);
    let bodies: Vec<Arc<CheckedBody>> =
        graph.functions.iter().map(|function| queries::body_check(db, function.instance)).collect();
    let held: Vec<Vec<Type>> = bodies.iter().map(|body| types_held(db, body)).collect();
    if bodies.iter().zip(&held).any(|(body, held)| unlowered_find(db, body, held).is_some()) {
        harness::not_supported("P10");
    }
    let mut reported: Vec<Violation> = Vec::new();
    let mut diagnostics = Vec::new();
    for (index, body) in bodies.iter().enumerate() {
        // A function's own mistakes are reported where they stand.
        if !body.is_clean() {
            continue;
        }
        let mut violations = graph.forbidden_calls_find(body);
        violations.extend(graph.recursion_find(index));
        if body.context_local.is_some() {
            violations.push(Violation::new("`context`", "`context`"));
        } else {
            violations.extend(forbidden_expressions_find(body));
            violations.extend(wide_scalars_find(db, &held[index]));
        }
        for violation in violations {
            if !reported.contains(&violation) {
                diagnostics.push(graph.violation_diagnostic(index, &violation));
                reported.push(violation);
            }
        }
    }
    diagnostics
}

impl<'graph> EntryCallGraph<'graph> {
    /// Follows every call a shader may make, breadth first.
    fn collect(db: Db<'graph>, entry: Declaration) -> Self {
        let first = ReachedFunction { instance: Instance::of(db, entry), called_at: None, calls: Vec::new() };
        let mut graph = Self { db, entry, functions: vec![first] };
        let mut caller = 0;
        while caller < graph.functions.len() {
            let body = queries::body_check(db, graph.functions[caller].instance);
            let expressions: &[Expression] = if body.is_clean() { &body.expressions } else { &[] };
            for (row, expression) in expressions.iter().enumerate() {
                let Expression::Call { callee, .. } = *expression else { continue };
                let instance = body.callees[callee as usize];
                if graph.call_violation(instance).is_some() {
                    continue;
                }
                let known = graph.functions.iter().position(|known| known.instance == instance);
                let called = known.unwrap_or(graph.functions.len());
                if known.is_none() {
                    let called_at = Some(CallSite { caller, offset: body.sites[row] });
                    graph.functions.push(ReachedFunction { instance, called_at, calls: Vec::new() });
                }
                let calls = &mut graph.functions[caller].calls;
                if !calls.contains(&called) {
                    calls.push(called);
                }
            }
            caller += 1;
        }
        graph
    }

    /// The calls of a function that no shader may make, one for each function called.
    fn forbidden_calls_find(&self, body: &CheckedBody) -> Vec<Violation> {
        let mut seen: Vec<Instance> = Vec::new();
        let mut violations = Vec::new();
        for expression in &body.expressions {
            let Expression::Call { callee, .. } = *expression else { continue };
            let instance = body.callees[callee as usize];
            if seen.contains(&instance) {
                continue;
            }
            seen.push(instance);
            violations.extend(self.call_violation(instance));
        }
        violations
    }

    fn call_violation(&self, callee: Instance) -> Option<Violation> {
        let function = instance_function(self.db, callee)?;
        let is_c_import = matches!(function.implementation, Implementation::CImport { .. });
        is_c_import.then(|| Violation::new("a `@c_import`", declaration_name(self.db, callee.declaration(self.db))))
    }

    /// The recursion the function at `index` closes, reported at the first function of its cycle that closes one.
    fn recursion_find(&self, index: usize) -> Option<Violation> {
        let called_again = self.cycle_closed_by(index)?;
        let is_earlier_ones = (0..index).any(|earlier| {
            self.cycle_closed_by(earlier).is_some() && self.reaches(earlier, index) && self.reaches(index, earlier)
        });
        let name = self.function_name(&self.functions[called_again]);
        (!is_earlier_ones).then(|| Violation::new("recursion", name))
    }

    /// The function the one at `caller` calls that leads back to it and was reached no later than it, as in every cycle
    /// one is.
    fn cycle_closed_by(&self, caller: usize) -> Option<usize> {
        let mut calls = self.functions[caller].calls.iter().copied();
        calls.find(|&called| called <= caller && self.reaches(called, caller))
    }

    /// Whether the function at `from` is the one at `to` or leads to it by its calls.
    fn reaches(&self, from: usize, to: usize) -> bool {
        let mut found = vec![from];
        let mut next = 0;
        while let Some(&function) = found.get(next) {
            if function == to {
                return true;
            }
            for &called in &self.functions[function].calls {
                if !found.contains(&called) {
                    found.push(called);
                }
            }
            next += 1;
        }
        false
    }

    /// The error of a rule broken in the function at `index`: at the entry's name, the calls secondary, the call path
    /// a note, R-091.
    fn violation_diagnostic(&self, index: usize, violation: &Violation) -> Diagnostic {
        let entry_name = declaration_name(self.db, self.entry);
        let message = format!("the shader `{entry_name}` reaches {}, which no shader may use", violation.rule);
        let mut path = self.path_to(index);
        path.push(&violation.construct);
        self.diagnostic_at_entry(index, message).with_note(path.join(" -> "))
    }

    /// An error at the entry's name with each call on the way to the function at `index` beside it.
    fn diagnostic_at_entry(&self, index: usize, message: String) -> Diagnostic {
        let mut diagnostic = Diagnostic::error(Code::ShaderInvalid, message);
        if let Some(span) = declaration_name_span(self.db, self.entry) {
            diagnostic = diagnostic.with_primary(span, "this entry");
        }
        let mut calls: Vec<Span> = Vec::new();
        let mut function = &self.functions[index];
        while let Some(call) = function.called_at {
            function = &self.functions[call.caller];
            let copy = queries::declaration_file_id(function.instance.declaration(self.db));
            calls.push(Span::new(copy, call.offset, call.offset + 1));
        }
        for call in calls.into_iter().rev() {
            diagnostic = diagnostic.with_secondary(call, "called here");
        }
        diagnostic
    }

    /// The names of the functions from the entry to the one at `index`.
    fn path_to(&self, index: usize) -> Vec<&str> {
        let mut function = &self.functions[index];
        let mut path = vec![self.function_name(function)];
        while let Some(call) = function.called_at {
            function = &self.functions[call.caller];
            path.push(self.function_name(function));
        }
        path.reverse();
        path
    }

    fn function_name(&self, function: &ReachedFunction) -> &'graph str {
        declaration_name(self.db, function.instance.declaration(self.db))
    }
}

/// What of a function's checked code no shader is lowered with yet.
enum Unlowered {
    ExpressionAt { row: usize },
    TypeHeld,
}

/// The first such of `body`, whose values are of the types `held`.
fn unlowered_find(db: Db<'_>, body: &CheckedBody, held: &[Type]) -> Option<Unlowered> {
    // What a body does with `context` is one error, whatever it holds besides.
    if body.context_local.is_some() {
        return None;
    }
    // `std` indexes an array by a `u64` and a pointer to it, which a shader's index, a `u32`, is lowered without.
    if let Some(row) = body.expressions.iter().position(is_array_index) {
        return Some(Unlowered::ExpressionAt { row });
    }
    // A matrix is a struct of its columns to the lowering, of which no index computed at run time picks one. The data
    // of a constant is a symbol of the host's program, which no shader reads.
    let is_unlowered = |place: &Place| matches!(place, Place::Named(_)) || is_column_computed(db, body, place);
    if let Some(place) = body.places.iter().position(is_unlowered) {
        let reads = |expression: &Expression| {
            let (Expression::Read(read) | Expression::Address(read)) = *expression else { return false };
            read as usize >= place
        };
        // A place is read through the places written after it.
        let row = body.expressions.iter().position(reads);
        return Some(row.map_or(Unlowered::TypeHeld, |row| Unlowered::ExpressionAt { row }));
    }
    held.iter().any(|&held| is_packed_storage(db, held)).then_some(Unlowered::TypeHeld)
}

/// Where the code that a shader entry reaches first holds what no shader is lowered with yet: the function, and in its
/// copy the first token of the expression that is it, or the function's name. For a function of `std/` it is the call
/// of the program's own that leads there.
pub(crate) fn unlowered_place_find(db: Db<'_>, entry: Declaration) -> Option<(Declaration, Span)> {
    let graph = EntryCallGraph::collect(db, entry);
    let bodies = graph.functions.iter().map(|function| queries::body_check(db, function.instance));
    let (mut holder, mut offset) =
        bodies.enumerate().find_map(|(index, body)| match unlowered_find(db, &body, &types_held(db, &body))? {
            Unlowered::ExpressionAt { row } => Some((index, Some(body.sites[row]))),
            Unlowered::TypeHeld => Some((index, None)),
        })?;
    while super::file_is_std(db, graph.functions[holder].instance.declaration(db).file(db))
        && let Some(call) = graph.functions[holder].called_at
    {
        holder = call.caller;
        offset = Some(call.offset);
    }
    let declaration = graph.functions[holder].instance.declaration(db);
    let span = offset.and_then(|start| token_span_from(db, declaration, start));
    Some((declaration, span.or_else(|| declaration_name_span(db, declaration))?))
}

/// Whether an expression indexes an array or a slice, which `std` does through a pointer to its elements.
fn is_array_index(expression: &Expression) -> bool {
    matches!(expression, Expression::Element { .. } | Expression::Bit { .. } | Expression::BitSet { .. })
}

/// Whether a place is a matrix's column by an index that is no number below the count of columns.
fn is_column_computed(db: Db<'_>, body: &CheckedBody, place: &Place) -> bool {
    let Place::Lane { place: object, index } = *place else { return false };
    if !body.place_types[object as usize].as_lanes(db).is_some_and(|lanes| lanes.is_matrix()) {
        return false;
    }
    let Expression::LaneIndex { index: written, count } = body.expressions[index as usize] else { return false };
    let Expression::Integer(bits) = body.expressions[written as usize] else { return true };
    body.integers[bits as usize] >= u128::from(count)
}

/// The expressions of a function that no shader may hold, whatever their types.
fn forbidden_expressions_find(body: &CheckedBody) -> Vec<Violation> {
    let forbidden = |expression: &Expression| match *expression {
        Expression::CallValue { .. } | Expression::Function(_) => {
            Some(Violation::new("a registry callback", "a function value"))
        }
        Expression::Address(place) if !is_bound(body, place) => {
            Some(Violation::new("a pointer to what no slot binds", "`&`"))
        }
        Expression::Dangling => Some(Violation::new("a pointer to what no slot binds", "a dangling pointer")),
        _ => None,
    };
    body.expressions.iter().filter_map(forbidden).collect()
}

/// The scalars past 32 bits among the types a function holds.
fn wide_scalars_find(db: Db<'_>, held: &[Type]) -> Vec<Violation> {
    let scalars = held.iter().filter_map(|held| held.as_scalar().or_else(|| held.as_lanes(db).map(|lanes| lanes.lane)));
    let wide = scalars.filter(|scalar| scalar.bits() > 32).map(|scalar| format!("`{scalar}`"));
    wide.map(|scalar| Violation::new(&scalar, &scalar)).collect()
}

/// Whether a type is an array's storage of `b1`, which packs them into words of 64 bits, R-277. The words are none of
/// the program's, and nothing lowers them for a shader yet.
fn is_packed_storage(db: Db<'_>, held: Type) -> bool {
    matches!(*held.key(db), TypeKey::Storage { element, .. } if element == Type::scalar(Scalar::B1))
}

/// The types a function holds, each once: of its locals and parameters and of its values before and after their places
/// convert them, then what those point to or are made of, however deep.
fn types_held(db: Db<'_>, body: &CheckedBody) -> Vec<Type> {
    // The checker counts lanes and iterations by a `u64` that is no value of the program's; the lowering narrows it.
    let limits = body.targets.iter().filter_map(limit_of);
    let lanes_written = body.expressions.iter().filter_map(lane_written_of);
    let lane_indices = body.places.iter().filter_map(lane_index_of).chain(lanes_written);
    let counts: BTreeSet<usize> = lane_indices.chain(limits).collect();
    let mut held: Vec<Type> = Vec::new();
    let mut hold = |written: Type| {
        if !held.contains(&written) {
            held.push(written);
        }
    };
    body.locals.iter().for_each(|local| hold(local.local_type));
    for (row, expression) in body.expressions.iter().enumerate() {
        let is_count = counts.contains(&row);
        if is_count && fits_32_bits(body, expression) {
            continue;
        }
        hold(body.types[row]);
        if !is_count {
            hold(body.converted[row]);
        }
    }
    let mut next = 0;
    while let Some(&outer) = held.get(next) {
        for part in parts_held(db, outer) {
            if held.len() < TYPES_HELD_MAX && !held.contains(&part) {
                held.push(part);
            }
        }
        next += 1;
    }
    held
}

fn lane_index_of(place: &Place) -> Option<usize> {
    let Place::Lane { index, .. } = place else { return None };
    Some(*index as usize)
}

/// The index as the program writes it, a literal's a `u64`, within the one that a lane is reached by.
fn lane_written_of(expression: &Expression) -> Option<usize> {
    let Expression::LaneIndex { index, .. } = expression else { return None };
    Some(*index as usize)
}

fn limit_of(target: &Target) -> Option<usize> {
    let Target::Loop { limit } = target else { return None };
    limit.map(|limit| limit as usize)
}

/// Whether a count the checker made a `u64` is one a `u32` holds: a number, or an index below a count of lanes.
fn fits_32_bits(body: &CheckedBody, expression: &Expression) -> bool {
    match *expression {
        Expression::Integer(bits) => u32::try_from(body.integers[bits as usize]).is_ok(),
        Expression::LaneIndex { .. } => true,
        _ => false,
    }
}

/// The types a type is directly made of. A bound texture is none of its fields, R-092, and `context` none of its own,
/// since no shader reaches it.
fn parts_held(db: Db<'_>, written: Type) -> Vec<Type> {
    if texture_of(db, written).is_some() {
        return Vec::new();
    }
    match *written.key(db) {
        TypeKey::Pointer { pointee, .. } => return vec![pointee],
        TypeKey::Storage { element, .. } => return vec![element],
        _ => {}
    }
    match members_of(db, written) {
        Members::Fields(fields) | Members::Overlaid(fields) => {
            fields.iter().filter(|field| field.of_context.is_none()).map(|field| field.field_type).collect()
        }
        Members::Variants(variants) => variants.iter().filter_map(|variant| variant.payload).collect(),
        Members::Values(_) | Members::Error | Members::None => Vec::new(),
    }
}

/// Whether a place lies in what a pointer reaches, which in a shader only a bound resource gives. A local that holds
/// such a pointer is itself bound by nothing.
fn is_bound(body: &CheckedBody, mut place: u32) -> bool {
    loop {
        match body.places[place as usize] {
            Place::Field { place: outer, .. }
            | Place::Lane { place: outer, .. }
            | Place::Swizzle { place: outer, .. } => place = outer,
            Place::Pointee(_) => return true,
            Place::Local(_) | Place::Value(_) | Place::Constant(_) | Place::Named(_) => return false,
        }
    }
}

// ------------------------------------------------------------------------------------------------------- its SPIR-V

/// The place of a check in its file: the file by its path from the project, and the line and byte column from 1.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShaderPlace {
    pub path: String,
    pub line: u32,
    pub column: u32,
}

const _: () = assert!(size_of::<ShaderPlace>() == 32);

/// Where the functions of a shader stand in their files. `functions` has one for each of `ShaderInput::functions`.
pub struct ShaderPlaces {
    functions: Vec<FunctionPlace>,
}

struct FunctionPlace {
    path: String,
    start: u32,
    lines: Arc<LineIndex>,
}

const _: () = assert!(size_of::<FunctionPlace>() == 40);

impl ShaderPlaces {
    pub(crate) fn from_input(db: Db<'_>, input: &ShaderInput) -> Self {
        struct FileLines {
            file: SourceFile,
            lines: Arc<LineIndex>,
        }
        const _: () = assert!(size_of::<FileLines>() == 16);
        let mut files_read: Vec<FileLines> = Vec::new();
        let functions = input.functions.iter().map(|function| {
            let declaration = function.instance.declaration(db);
            let file = declaration.file(db);
            let known = files_read.iter().find(|read| read.file == file).map(|read| Arc::clone(&read.lines));
            let lines = known.unwrap_or_else(|| {
                let lines = Arc::new(LineIndex::new(file.text(db).bytes()));
                files_read.push(FileLines { file, lines: Arc::clone(&lines) });
                lines
            });
            let start = queries::declaration_start(db, declaration).expect("a checked function stands in its file");
            FunctionPlace { path: path_from_project(db, file), start, lines }
        });
        Self { functions: functions.collect() }
    }

    /// The place of the byte `offset` of the copy of the function at `function`.
    pub fn place(&self, function: usize, offset: u32) -> ShaderPlace {
        let function = &self.functions[function];
        let position = function.lines.position(function.start + offset);
        ShaderPlace { path: function.path.clone(), line: position.line, column: position.column }
    }
}

/// A file's path as every machine and every directory a build starts in gives it, so the shader's bytes are the same.
fn path_from_project(db: Db<'_>, file: SourceFile) -> String {
    let (path, layout) = (file.path(db), layout(db));
    if let Ok(shipped) = path.strip_prefix(&layout.library.root) {
        return shipped.display().to_string();
    }
    path.strip_prefix(&layout.project).unwrap_or(path).display().to_string()
}

/// A rule the back end holds an entry to and that it breaks. The function that breaks it is an index of
/// `ShaderInput::functions`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShaderRefusal {
    pub function: u32,
    pub rule: String,
}

const _: () = assert!(size_of::<ShaderRefusal>() == 32);

/// What compiling an entry gave. It is its SPIR-V, the rule of the back end that it breaks as the error at its name, the
/// phase that it or what it calls waits for, or `Broken` where these have errors, reported where they stand.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum ShaderCode {
    Spirv(Arc<[u8]>),
    Refused(Arc<Diagnostic>),
    Awaits(&'static str),
    Broken,
}

const _: () = assert!(size_of::<ShaderCode>() == 24);

/// `shader_code`'s body: the entry through the back end.
pub(crate) fn shader_code_build(db: Db<'_>, compiler: ShaderCompiler, entry: Declaration) -> ShaderCode {
    let input = match shader_input_build(db, entry) {
        Ok(input) => input,
        Err(phase) => return phase.map_or(ShaderCode::Broken, ShaderCode::Awaits),
    };
    let functions: Vec<Instance> = input.functions.iter().map(|function| function.instance).collect();
    match compiler(input) {
        Ok(bytes) => ShaderCode::Spirv(bytes.into()),
        Err(refusal) => {
            let breaking = functions[refusal.function as usize];
            ShaderCode::Refused(Arc::new(refusal_diagnostic(
                &EntryCallGraph::collect(db, entry),
                breaking,
                &refusal.rule,
            )))
        }
    }
}

/// The error of a rule of the back end that a function the entry reaches breaks, at the entry's name, R-091.
fn refusal_diagnostic(graph: &EntryCallGraph<'_>, breaking: Instance, rule: &str) -> Diagnostic {
    let index = graph.functions.iter().position(|reached| reached.instance == breaking).unwrap_or(0);
    let message = format!("the shader `{}` does not compile: {rule}", declaration_name(graph.db, graph.entry));
    let diagnostic = graph.diagnostic_at_entry(index, message);
    if index == 0 { diagnostic } else { diagnostic.with_note(graph.path_to(index).join(" -> ")) }
}

impl BodyChecker<'_> {
    /// `gpu.spirv(entry)`, R-093: the entry's SPIR-V as a compile time `Slice(*u8)`.
    pub(super) fn spirv_check(&mut self, argument: NodeIndex) -> u32 {
        let Some(entry) = self.shader_entry_named(argument) else { return self.error_expression() };
        let instance = Instance::of(self.db, entry);
        if !self.body.shader_entries.contains(&instance) {
            self.body.shader_entries.push(instance);
        }
        match queries::shader_code(self.db, entry) {
            ShaderCode::Spirv(bytes) => {
                let name = declaration_name(self.db, entry);
                self.constant_bytes_push(&bytes, name, argument)
            }
            ShaderCode::Refused(error) => {
                let call = self.view.span(argument);
                self.body.diagnostics.push(Diagnostic::clone(&error).with_secondary(call, "its SPIR-V is taken here"));
                self.error_expression()
            }
            ShaderCode::Awaits(phase) => self.value_waits(phase),
            ShaderCode::Broken => self.error_expression(),
        }
    }

    /// The `@shader` entry an argument names, `None` once a mistake is reported.
    fn shader_entry_named(&mut self, argument: NodeIndex) -> Option<Declaration> {
        let named = self.node_named(FoldRef::syntax(argument));
        let functions = named.and_then(|node| self.functions_named_by(node));
        let (Some(node), Some(functions)) = (named, functions) else {
            // A name that means nothing has its own error.
            let value = self.expression_check(argument, None);
            if !self.type_of(value).is_error() {
                self.entry_wanted_report("this is no function", argument);
            }
            return None;
        };
        self.function_name_seen(node, functions[0]);
        let signatures = functions.iter().map(|&function| queries::declaration_signature(self.db, function));
        let mut is_in_error = false;
        let mut entries = Vec::new();
        for (signature, &function) in signatures.zip(&functions) {
            is_in_error |= !signature.diagnostics.is_empty();
            if signature.shader.is_some() {
                entries.push(function);
            }
        }
        match entries.as_slice() {
            [entry] => return Some(*entry),
            [] if is_in_error => {}
            [] => {
                let name = declaration_name(self.db, functions[0]);
                self.entry_wanted_report(&format!("`{name}` has no `@shader` mark"), argument);
            }
            _ => {
                let name = declaration_name(self.db, functions[0]);
                self.entry_wanted_report(&format!("`{name}` names {} entries", entries.len()), argument);
            }
        }
        None
    }

    fn entry_wanted_report(&mut self, found: &str, argument: NodeIndex) {
        let message = format!("this function takes the name of one `@shader` entry, and {found}");
        self.error(Code::ArgumentsInvalid, message, self.view.span(argument), "no entry");
    }
}
