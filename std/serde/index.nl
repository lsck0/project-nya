//! Any type to and from a document through reflection, R-177: JSON on the wire, `.ns` for data programs write and read,
//! R-408, R-409, and `.nc`, which it reads alone, for configuration a person writes, R-410, R-411.
//!
//! All forms share one walk over the type, so they have the same field rules and the same errors, and no tree of
//! dynamic values stands between a document and its value. What a document holds, why it does not read and how it
//! differs is there to look at: `Failure` in every error, `check` for all of a document's errors at once, `mend` for a
//! value in spite of them, `ns_dump` and `ns_difference` for a binary file, `differences` for two values,
//! `json_schema_write` for a type. A value tagged `#secret`, R-208, shows in none of them, nor does anything about what
//! is in it.
//!
//! Writing a type that holds a secret does not compile unless the call passes `.redact`, for what is shown, or
//! `.write`, for what is read back, `serde.json_write(&mut out, value, .{}, .redact)`. Reading one that was left out is
//! the error `redacted`.
//!
//! No document traps or costs more than a constant times its size: each bound is an error with its place. A request
//! body is JSON or `.ns`; `.nc` belongs to files the program's owner writes.
//!
//! `plain_write` and `plain_read` are the fewest bytes of a value for a message between two runs of one build, and
//! carry neither names nor a schema.
//!
//! What has to be shown of this directory by running it:
//!
//! 1. No trap on any bytes, for `json_parse`, `ns_parse`, `nc_parse`, `ns_dump`, `ns_difference`, `ns_version` and
//!    `check`, over one type with every shape and an arena whose budget ends at a random push.
//! 2. The same for binary files whose schema is a mutated one, its types and references changed and the checksum made
//!    again.
//! 3. No influence of a secret: two documents that differ in secrets alone give equal errors, logs, differences, dumps
//!    and other fields, the secret standing behind every wrapper and as a map's key.
//! 4. A round trip of every shape, compared by bits, and written again, by bytes; and a dump read as text. With types
//!    that attach `parse` and `format`, tagged ones among them, and with flags.
//! 5. Steps and arena bytes at most a constant times the document, for each reader; for `ns_dump` over structs of one
//!    field nested a hundred deep, and for a binary read with `skipped` of many records that lost the same key; and
//!    for more than `FINDINGS_MAX` lost names in every form, all of which `skipped` and `skipped_more` count.
//! 6. What an `.nc` expression gives against the compiler, R-411, weighted to branches not taken with a division by
//!    zero or an overflow inside a literal.
//! 7. `std/serde/exact` against integers of any size, at 2,047 to 2,049 bits and exponents of 650 to 683.
//! 8. `mend` over documents with bytes changed, cut and put in: it ends, traps never, gives a value whenever the root
//!    has defaults and no secret was left out, has no fault exactly where the strict read succeeds, and keeps each
//!    field whose line was not touched, but for those inside of a value that the change broke. Among the changes: a
//!    closing line taken out, which costs no other field; any one line taken out, where a lost opening line may cost
//!    fields around it; and one byte of the first line of an `.ns` text, which costs none but where it makes a version
//!    number wrong or puts a `.` or a `(` before the `ns`.
//! 9. A `Keyed` written under one enum and read under another whose keys are reordered, added and taken away: each key
//!    in both keeps its value, in every form, the binary one with an equal schema and with another.
//!
//! What a program sees is named here; the files of the directory share more among themselves, each saying so on top.
scope serde;

const evaluator := scope "std/serde/nc_evaluator";
const inputs := scope "std/serde/input";
const inspect := scope "std/serde/inspect";
const json := scope "std/serde/json";
const json_schema := scope "std/serde/json_schema";
const mending := scope "std/serde/mend";
const ns := scope "std/serde/ns";
const ns_schema := scope "std/serde/ns_schema";
const plain := scope "std/serde/plain";
const types := scope "std/serde/type";

pub const Serializable := types.Serializable;
pub const Document := types.Document;
pub const Since := types.Since;
pub const Raw := types.Raw;
pub const Secrets := types.Secrets;

pub const Failure := inputs.Failure;
pub const Error := inputs.Error;
pub const DEPTH_MAX := inputs.DEPTH_MAX;
pub const FINDINGS_MAX := inputs.FINDINGS_MAX;
pub const REDACTED := inputs.REDACTED;

pub const json_parse := json.json_parse;
pub const json_write := json.json_write;
pub const JsonOptions := json.JsonOptions;
pub const Absent := json.Absent;
pub const Surrogates := json.Surrogates;
pub const UnknownFields := json.UnknownFields;

pub const ns_parse := ns.ns_parse;
pub const ns_write := ns.ns_write;
pub const ns_write_binary := ns.ns_write_binary;
pub const ns_version := ns.ns_version;
pub const NsOptions := ns.NsOptions;

pub const nc_parse := evaluator.nc_parse;
pub const NcOptions := evaluator.NcOptions;
pub const Site := evaluator.Site;

pub const is_plain := plain.is_plain;
pub const plain_write := plain.plain_write;
pub const plain_read := plain.plain_read;
pub const plain_copy := plain.plain_copy;
pub const plain_bytes_max := plain.plain_bytes_max;
pub const PlainSecrets := plain.Secrets;
pub const PlainReadError := plain.ReadError;
pub const PlainWriteError := plain.WriteError;

pub const mend := mending.mend;
pub const Mended := mending.Mended;
pub const Fault := mending.Fault;

pub const check := inspect.check;
pub const differences := inspect.differences;
pub const ns_dump := inspect.ns_dump;
pub const ns_difference := ns_schema.ns_difference;
pub const json_schema_write := json_schema.json_schema_write;
pub const SchemaOptions := json_schema.SchemaOptions;
