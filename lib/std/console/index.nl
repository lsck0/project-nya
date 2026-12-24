//! The console of a running program: commands and variables a person, a game's overlay, a script, another program or an
//! agent uses to look into it and to change it.
//!
//! A command is a function tagged `#console.Command`, a variable a function tagged `#console.Variable`. Both are found
//! while compiling, wherever they stand, and nothing registers them. The commands of `std` itself come with this module.
//!
//! ```nya
//! let shell := console.Console.create()!;
//! defer shell.close();
//! let prompt := console.Prompt.create(shell, context.allocator)!;
//! defer prompt.close();
//! for frame in 0 .. {
//!     prompt.insert(typed);
//!     shell.tick(frame);
//!     prompt.tick();
//! }
//! ```
//!
//! Nothing outside the program reaches it until `std/control` or `std/mcp` is opened on it.
scope console;

const builtin := scope "std/console/builtin";
const calls := scope "std/console/call";
const commands := scope "std/console/command";
const completion := scope "std/console/complete";
const lines := scope "std/console/line";
const names := scope "std/console/name";
const prompts := scope "std/console/prompt";
const shell := scope "std/console/shell";
const tooling := scope "std/console/tool";
const variables := scope "std/console/variable";

pub const Command := commands.Command;
pub const Effect := commands.Effect;
pub const Role := commands.Role;
pub const CommandInformation := commands.Information;
pub const Input := commands.Input;
pub const PARAMETERS_MAX := commands.PARAMETERS_MAX;
pub const schema_write := commands.schema_write;
/// Every command and every variable of the program. What a caller may see of them `Console.allows` says.
pub const COMMANDS := commands.INFORMATION;
pub const VARIABLES := variables.INFORMATION;
pub const command_find := commands.find;
pub const is_secret_line := commands.is_secret_line;

pub const Variable := variables.Variable;
pub const VariableInformation := variables.Information;
pub const SetError := variables.SetError;
pub const variable_read := variables.read;
pub const variable_write := variables.write;
pub const variable_find := variables.find;

pub const Call := calls.Call;
pub const Caller := calls.Caller;
pub const Origin := calls.Origin;
pub const Person := calls.Person;
pub const Hold := calls.Hold;
pub const Attachment := calls.Attachment;
pub const TOKEN_SUFFIX := calls.TOKEN_SUFFIX;

pub const Console := shell.Console;
pub const Options := shell.Options;
pub const Ticket := shell.Ticket;
pub const Answer := shell.Answer;
pub const Status := shell.Status;
pub const Refused := shell.Refused;
pub const ScriptOptions := shell.ScriptOptions;
pub const ScriptError := shell.ScriptError;
pub const BindOptions := shell.BindOptions;
pub const BindError := shell.BindError;
pub const Notice := shell.Notice;
pub const FollowError := shell.FollowError;
pub const Subject := shell.Subject;
pub const BoundLine := shell.BoundLine;
pub const Entry := shell.Entry;
pub const Entered := shell.Entered;
pub const Outcome := shell.Outcome;
pub const ReplayError := shell.ReplayError;
pub const Recording := shell.Recording;

pub const Time := builtin.Time;

pub const LineError := lines.LineError;
pub const LINE_BYTES_MAX := lines.LINE_BYTES_MAX;
pub const quoted := lines.quoted;

pub const Candidate := names.Candidate;
pub const Candidates := names.Candidates;
pub const Hint := completion.Hint;
pub const hint := completion.hint;
pub const Found := completion.Found;
pub const search := completion.search;
pub const CommandName := completion.CommandName;
pub const VariableName := completion.VariableName;

pub const Prompt := prompts.Prompt;
pub const Line := prompts.Line;
pub const LineKind := prompts.LineKind;

pub const Tool := tooling.Tool;
pub const tools := tooling.tools;
