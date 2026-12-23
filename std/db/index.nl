//! SQLite, with SQLCipher's encryption, sqlite-vec and sqlean's functions in it: one file, any number of threads.
//!
//! ```nya
//! let database := db.Database.open("notes.db")!;
//! defer database.close();
//! let connection := database.connect()!;
//! defer connection.close();
//! _ = connection.execute(sql"insert into notes (title) values ({title})")!;
//! ```
//!
//! A `Database` is shared by every thread, and each thread has a `Connection` of its own. SQL is `std/sql`'s type, never
//! a `String`, so what a user typed is always a bound value. Models, their tables and their migrations are `std/orm`'s.
//!
//! Every byte SQLite reads or writes crosses `context.files`, its waits and dates `context.clock`, its randomness
//! `context.entropy`: a simulated program has a simulated database. `context.live` lists each database, connection,
//! transaction and writer, and each statement that waits or is slow; `Database.records` keeps the last statements.
scope db;

const backup := scope "std/db/backup";
const blob := scope "std/db/blob";
const connection := scope "std/db/connection";
const database := scope "std/db/database";
const failure := scope "std/db/failure";
const migrate := scope "std/db/migrate";
const notice := scope "std/db/notice";
const record := scope "std/db/record";
const retention := scope "std/db/retention";
const writer := scope "std/db/writer";

pub const Constraint := failure.Constraint;
pub const ConstraintKind := failure.ConstraintKind;
pub const Error := failure.Error;
pub const Failure := failure.Failure;
pub const Holder := failure.Holder;

pub const Database := database.Database;
pub const Journal := database.Journal;
pub const KEY_BYTES := database.KEY_BYTES;
pub const KeyError := database.KeyError;
pub const Options := database.Options;
pub const Synchronous := database.Synchronous;
pub const key_from_environment := database.key_from_environment;
pub const sqlite_version := database.sqlite_version;
pub const vector_version := database.vector_version;

pub const Changed := connection.Changed;
pub const Connection := connection.Connection;
pub const PlanStep := connection.PlanStep;
pub const QueryOptions := connection.QueryOptions;
pub const Row := connection.Row;
pub const Rows := connection.Rows;
pub const Statement := connection.Statement;
pub const Statistics := connection.Statistics;

pub const RECORDS_KEPT := record.RECORDS_KEPT;
pub const Record := record.Record;

pub const PostError := writer.PostError;
pub const WriteError := writer.WriteError;
pub const Writer := writer.Writer;
pub const WriterOptions := writer.WriterOptions;
pub const WriterStatistics := writer.WriterStatistics;

pub const MigrationError := migrate.MigrationError;
pub const Orphaned := migrate.Orphaned;
pub const Plan := migrate.Plan;
pub const Step := migrate.Step;
pub const StepFailure := migrate.StepFailure;

pub const BackupError := backup.BackupError;
pub const BackupOptions := backup.BackupOptions;
pub const RestoreError := backup.RestoreError;
pub const RestoreOptions := backup.RestoreOptions;
pub const restore := backup.restore;
pub const Checkpoint := backup.Checkpoint;
pub const Checkpointed := backup.Checkpointed;

pub const BLOB_BYTES_MAX := blob.BLOB_BYTES_MAX;
pub const BlobError := blob.BlobError;
pub const BlobId := blob.BlobId;
pub const BlobInformation := blob.BlobInformation;
pub const BlobStore := blob.BlobStore;

pub const Pruned := retention.Pruned;
pub const Retention := retention.Retention;

pub const Change := notice.Change;
pub const Notice := notice.Notice;
pub const Operation := notice.Operation;
pub const Subscription := notice.Subscription;
