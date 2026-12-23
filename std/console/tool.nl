//! The commands a caller may run, each described for a program: its arguments as a JSON Schema and what it does.
scope tool;

const arena := scope "std/arena";
const calls := scope "std/console/call";
const commands := scope "std/console/command";
const list := scope "std/list";
const serde := scope "std/serde";
const shell := scope "std/console/shell";
const text := scope "std/text";

pub const Tool := struct {
    name: String;
    description: String;
    effect: commands.Effect;
    /// An object, as `std/serde` reads the arguments of the command.
    schema: serde.Raw;
};

pub const tools := fn(
    console: shell.Console,
    caller: *calls.Caller,
    memory: *mut arena.Arena,
) -> Result(Slice(*Tool), serde.Error) {
    let mut found: list.DynamicArray(Tool) = .create(memory);
    for command in commands.INFORMATION {
        if command.hidden or not console.allows(caller, .command(command)) {
            continue;
        }
        let mut schema := text.Buffer.create(memory);
        commands.schema_write(command.position, &mut schema)!;
        found.push(
            .{
                name = command.name,
                description = command.documentation,
                effect = command.effect,
                schema = .{ text = schema.view() },
            },
        )!;
    }
    return .value(found.items);
};
