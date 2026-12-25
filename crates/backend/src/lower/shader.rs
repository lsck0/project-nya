//! A `@shader` entry written in nya to the `codegen_spirv::Shader` the SPIR-V backend takes, R-090, `shader_lower`:
//!
//! 1. `function_lower_with_regions` lowers the entry and every function it calls to nya IR, wrapping as R-095 says, and
//!    notes its regions.
//! 2. `functions_sites_place` names the file, line and column of each check, R-121, in a build that names lines.
//! 3. `parameters_of`, `stage_mark` and `struct_names` restate the marks and names in the backend's terms.
//!
//! `spirv_compile` goes on from there to the bytes of `gpu.spirv`, R-093, as the front end's `ShaderCompiler`. They
//! name no line, whose number an edit above the entry would change, R-381: a question in `docs/TODO.md`.

use std::sync::Arc;

use frontend::check::{
    ParameterRole, SampledTexture, ShaderFunction, ShaderInput, ShaderMark, ShaderPlaces, ShaderRefusal, ShaderStage,
};
use frontend::lang::Scalar;
use harness::meter::{Owner, owner_enter};

use super::{Arithmetic, SymbolTable, class_of, function_lower_with_regions, functions_sites_place, ir_type};
use crate::codegen_spirv::{
    Binding, Form, Mark, Parameter, Shader, ShaderError, Stage, StructName, Texture, shader_generate,
};
use crate::ir::{Module, Type};

/// The SPIR-V of an entry that checked, in the bytes SDL takes, or the rule that it breaks.
pub fn spirv_compile(input: ShaderInput) -> Result<Vec<u8>, ShaderRefusal> {
    let shader = shader_lower(input, None);
    match shader_generate(&shader, Form::Combined) {
        Ok(code) => Ok(code.bytes()),
        Err(ShaderError::Refused { function, rule, .. }) => Err(ShaderRefusal { function, rule }),
        // The IR is the compiler's own, so the crash funnel reports it.
        Err(error) => panic!("{error}"),
    }
}

/// The shader of an entry that checked. Its module names the lines of its checks where `places` are given, R-094.
pub fn shader_lower(input: ShaderInput, places: Option<&ShaderPlaces>) -> Shader {
    let _owner = owner_enter(Owner::Lower);
    let _span = harness::probe!("lower.shader", input.functions.len() as u64);
    let mut table = SymbolTable::default();
    let mut functions = Vec::with_capacity(input.functions.len());
    let mut regions = Vec::with_capacity(input.functions.len());
    for function in &input.functions {
        let lowered = function_lower_with_regions(&function.input, &mut table, Arithmetic::Wrapping);
        functions.push(lowered.function);
        regions.push(lowered.regions);
    }
    let mut module = Module { name: input.name.clone(), symbols: table.symbols, functions, entry: None };
    if let Some(places) = places {
        functions_sites_place(&mut module, |function, offset| {
            let place = places.place(function, offset);
            (place.path, place.line, place.column)
        });
    }
    Shader {
        module: Arc::new(module),
        entry: 0,
        stage: stage_of(input.stage),
        workgroup: [0; 3],
        parameters: parameters_of(&input),
        result: input.result.iter().map(|&mark| stage_mark(mark)).collect(),
        names: struct_names(&input.functions),
        builtins: Vec::new(),
        regions,
        is_wide: false,
        has_lines: places.is_some(),
        name: input.name,
    }
}

fn stage_of(stage: ShaderStage) -> Stage {
    match stage {
        ShaderStage::Vertex => Stage::Vertex,
        ShaderStage::Fragment => Stage::Fragment,
        ShaderStage::Compute => Stage::Compute,
    }
}

fn parameters_of(input: &ShaderInput) -> Vec<Parameter> {
    // A shader's function has one layout for each of its aggregates, `layouts_each`.
    let layouts: Vec<Type> = (0..input.functions[0].input.aggregates.len() as u32).map(Type::layout).collect();
    let mut parameters = Vec::with_capacity(input.parameters.len());
    for parameter in &input.parameters {
        let binding = match &parameter.role {
            ParameterRole::Input(marks) => Binding::Input(marks.iter().map(|&mark| stage_mark(mark)).collect()),
            ParameterRole::Uniform { slot, value } => {
                Binding::Uniform { slot: *slot, value: ir_type(*value, &layouts) }
            }
            ParameterRole::Sampler { slot, texture } => {
                Binding::Sampler { slot: *slot, texture: sampled_texture(*texture) }
            }
            ParameterRole::VertexIndex => Binding::VertexIndex,
            ParameterRole::InstanceIndex => Binding::InstanceIndex,
        };
        parameters.push(Parameter { name: parameter.name.clone(), binding });
    }
    parameters
}

/// A sampler reads `f32` or `f32x4`, which the checker held.
fn sampled_texture(texture: SampledTexture) -> Texture {
    let is_depth = texture.texel == frontend::check::Type::scalar(Scalar::F32);
    let lanes = if is_depth { 1 } else { 4 };
    Texture { class: class_of(Scalar::F32), lanes, is_volume: texture.is_volume }
}

fn stage_mark(mark: Option<ShaderMark>) -> Mark {
    match mark {
        None => Mark::Location,
        Some(ShaderMark::Position) => Mark::Position,
        Some(ShaderMark::Target(target)) => Mark::Target(target),
        Some(mark) => panic!("the checker lets no field or result be `{mark}`"),
    }
}

fn struct_names(functions: &[ShaderFunction]) -> Vec<StructName> {
    let mut names = Vec::new();
    for (index, function) in functions.iter().enumerate() {
        for written in &function.structs {
            names.push(StructName {
                function: index as u32,
                value_type: Type::layout(written.aggregate),
                name: written.name.clone(),
                fields: written.fields.clone(),
            });
        }
    }
    names
}
