//! A `@shader` entry written in nya to the `codegen_spirv::Shader` the SPIR-V backend takes, R-090, `shader_lower`:
//!
//! 1. `Database::shader_input` gives the entry and every function it calls, checked, with the marks read.
//! 2. `function_lower_with_regions` lowers each to nya IR, wrapping as R-095 says, and notes its regions.
//! 3. `check_sites_place` names the file, line and column of each check, R-121.
//! 4. `parameters_of`, `stage_mark` and `struct_names` restate the marks and names in the backend's terms.

use std::path::Path;
use std::sync::Arc;

use frontend::check::{ParameterRole, SampledTexture, ShaderFunction, ShaderInput, ShaderMark, ShaderStage};
use frontend::database::Declaration;
use frontend::diagnostic::LineIndex;
use frontend::lang::Scalar;
use frontend::loader::Loaded;

use super::{Arithmetic, SymbolTable, class_of, function_lower_with_regions, functions_sites_place, ir_type};
use crate::codegen_spirv::{Binding, Mark, Parameter, Shader, Stage, StructName, Texture};
use crate::ir::{Module, Type};

/// The shader of an entry that checked, `None` for any other declaration. A check names its file as `path_shown` writes
/// it, and the module names its lines when it `has_lines`, R-094.
pub fn shader_lower(
    loaded: &Loaded,
    entry: Declaration,
    path_shown: impl Fn(&Path) -> String,
    has_lines: bool,
) -> Option<Shader> {
    let input = loaded.database.shader_input(entry)?;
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
    check_sites_place(loaded, &input.functions, &mut module, path_shown);
    Some(Shader {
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
        has_lines,
        name: input.name,
    })
}

/// Gives each check of the shader's functions the place in its file that it stands for, R-121.
fn check_sites_place(
    loaded: &Loaded,
    functions: &[ShaderFunction],
    module: &mut Module,
    path_shown: impl Fn(&Path) -> String,
) {
    let database = &loaded.database;
    functions_sites_place(module, |function, offset| {
        let declaration = functions[function].instance.declaration(database);
        let file = declaration.file(database);
        let Some(start) = database.declaration_start(declaration) else {
            panic!("a lowered declaration stands in its file")
        };
        let position = LineIndex::new(database.text(file).bytes()).position(start + offset);
        (path_shown(database.path(file)), position.line, position.column)
    });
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
