//! The compiler cache every worktree shares, PROJECT_SPEC, Decisions of 2026-12-24. `devenv.nix` compiles this file
//! alone, with rustc, into the devenv's `compiler-cache`, which `RUSTC_WRAPPER` names. It serves Rust alone: the `cc`
//! crate takes no wrapper of that name for C and C++.
//!
//! In goes one command, `compiler-cache <rustc> <arguments>`, and out comes what the compiler writes:
//!
//! 1. A compile the cache does not serve runs as it is: `compile_is_shared`.
//! 2. The server, which only reads and writes the cache on the local disk, starts in a unit of its own when none
//!    listens, and proves that it answers: `server_reach`.
//! 3. The pinned sccache looks the compile up and runs the compiler itself on a miss, inside the caller's `fence`. It
//!    speaks to the server through this process, which ends a conversation that stalls: `compile_through_cache`.
//! 4. Where the server or sccache itself fails, the compiler runs as it is: `compiler_command`.
//!
//! `compiler-cache --show-stats` and sccache's other options go to the same server.

use std::env;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The pinned sccache and its configuration, which `devenv.nix` sets as it compiles this file.
const SCCACHE: Option<&str> = option_env!("NYA_SCCACHE");
const SCCACHE_CONFIGURATION: Option<&str> = option_env!("NYA_SCCACHE_CONFIGURATION");
/// `sccache-<version>`: two versions never meet at one socket or in one directory.
const SCCACHE_NAME: Option<&str> = option_env!("NYA_SCCACHE_NAME");

/// How the names of the variables sccache reads begin, all replaced by the project's own.
const SCCACHE_VARIABLES: &str = "SCCACHE_";
/// How the lines sccache writes about itself begin.
const SCCACHE_MESSAGE: &[u8] = b"sccache: ";
/// The compilers whose arguments are rustc's.
const RUST_COMPILERS: [&str; 2] = ["rustc", "clippy-driver"];
/// The exit code of rustc for a source it refuses.
const COMPILE_ERROR: i32 = 1;
/// The variables a crate reads to hold a path in its output: a compile that reads one is shared only where it has the
/// same value. `OUT_DIR` is none of them: the dependencies that read it, serde and thiserror among them, only include
/// the file a build script wrote there, and its text is part of the key.
const PATH_VARIABLES: &str = "CARGO_MANIFEST_DIR,CARGO_MANIFEST_PATH";

/// What the server's unit may take, which compiles nothing.
const SERVER_LIMITS: [&str; 4] = ["MemoryMax=2G", "MemorySwapMax=0", "Nice=10", "OOMScoreAdjust=500"];
/// How long the server waits for a next compile before it ends.
const SERVER_IDLE_SECONDS: &str = "7200";
const SERVER_START_LIMIT: Duration = Duration::from_secs(10);
const SERVER_POLL: Duration = Duration::from_millis(20);
/// How long a unit that does not run yet may be one another build is starting.
const UNIT_START_GRACE: Duration = Duration::from_secs(2);
/// The largest compile the server stores, 64 MiB compressed: sccache's own limit, 8 MiB, drops the large crates
/// without a word. The project's largest is 12 MB. One library of 180 MB, uncompressed, peaked the server at 486 MB,
/// so several of the largest fit into its memory side by side.
const SERVER_MESSAGE_LIMIT: &str = "SCCACHE_MAX_FRAME_LENGTH=67108864";
/// How long the server may take for its first answer, and for each one after it, which may write a library to the disk.
const PROBE_LIMIT: Duration = Duration::from_secs(2);
const ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// A message of the pinned sccache's protocol is its length, big endian, and as many bytes, which begin with the number
/// of its kind, little endian. This one asks for the store's description, the first request of every compile.
const HANDSHAKE_REQUEST: [u8; 8] = [0, 0, 0, 4, 5, 0, 0, 0];
const HANDSHAKE_ANSWER: [u8; 4] = [6, 0, 0, 0];

/// Where the server listens and keeps the cache.
struct Server {
    name: String,
    program: PathBuf,
    configuration: PathBuf,
    socket: PathBuf,
    cache: PathBuf,
}

/// What a server's socket gave.
enum Probe {
    Answered(UnixStream),
    /// Something listens and does not answer as a server does.
    Broken,
    NobodyListens,
}

fn main() -> ExitCode {
    let words: Vec<OsString> = env::args_os().skip(1).collect();
    let Some(first) = words.first() else {
        eprintln!("usage: compiler-cache <rustc> <arguments> | compiler-cache --show-stats");
        return ExitCode::from(2);
    };
    if first == "--version" {
        return version_print();
    }
    let server = server_find();
    if first.as_encoded_bytes().starts_with(b"-") {
        return option_run(server, &words);
    }
    if let Some(server) = server
        && let Ok(directory) = env::current_dir()
        && compile_is_shared(&words)
        && let Some(connection) = server_reach(&server)
        && let Some(output) = compile_through_cache(&server, connection, &words, &directory)
    {
        return output_print(&output);
    }
    become_command(compiler_command(&words))
}

/// The pinned sccache's version, which needs no server and no place for one.
fn version_print() -> ExitCode {
    let Some(program) = SCCACHE else {
        eprintln!("compiler-cache: not the devenv's build of it: enter the devenv");
        return ExitCode::FAILURE;
    };
    let mut command = Command::new(program);
    command.arg("--version");
    become_command(command)
}

fn option_run(server: Option<Server>, words: &[OsString]) -> ExitCode {
    let Some(server) = server else {
        eprintln!("compiler-cache: HOME or XDG_RUNTIME_DIR unset, or not the devenv's build of it: enter the devenv");
        return ExitCode::FAILURE;
    };
    if server_reach(&server).is_none() {
        eprintln!("compiler-cache: no server answers at {}", server.socket.display());
        return ExitCode::FAILURE;
    }
    become_command(sccache_command(&server, &server.socket, words))
}

/// The server of this user, `None` where there is no place for its socket or its cache.
fn server_find() -> Option<Server> {
    let name = SCCACHE_NAME?;
    let runtime = directory_variable("XDG_RUNTIME_DIR")?;
    let caches = directory_variable("XDG_CACHE_HOME").or_else(|| Some(directory_variable("HOME")?.join(".cache")))?;
    Some(Server {
        name: name.to_owned(),
        program: SCCACHE?.into(),
        configuration: SCCACHE_CONFIGURATION?.into(),
        socket: runtime.join(format!("project-nya-{name}.sock")),
        cache: caches.join("project-nya").join(name),
    })
}

fn directory_variable(name: &str) -> Option<PathBuf> {
    env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute())
}

/// Whether other checkouts can use what the compile writes: a library's whose source stands in no checkout. The
/// project's own crates are incremental in development, which cargo keeps itself, and in release hold the paths of
/// their checkout in their debug information, whichever workspace of the checkout builds them.
fn compile_is_shared(words: &[OsString]) -> bool {
    let Some((compiler, arguments)) = words.split_first() else { return false };
    let name = Path::new(compiler).file_name().and_then(OsStr::to_str).unwrap_or_default();
    if !RUST_COMPILERS.contains(&name) {
        return false;
    }
    let arguments: Vec<&str> = arguments.iter().filter_map(|argument| argument.to_str()).collect();
    let builds_library =
        arguments.windows(2).any(|pair| pair[0] == "--crate-type" && matches!(pair[1], "lib" | "rlib"));
    let is_incremental = arguments.iter().any(|argument| argument.contains("incremental="));
    let Some(source) = arguments.iter().find(|argument| argument.ends_with(".rs")) else { return false };
    let source = Path::new(source);
    builds_library && !is_incremental && source.is_absolute() && !checkout_holds(source)
}

/// Whether `path` stands in a checkout: a worktree's `.git` is a file.
fn checkout_holds(path: &Path) -> bool {
    path.ancestors().any(|ancestor| ancestor.join(".git").exists())
}

/// A connection to a server that answers, started when none listens. A second build that starts it at the same time
/// finds the unit's name taken and waits for the first one's.
fn server_reach(server: &Server) -> Option<UnixStream> {
    match server_probe(server) {
        Probe::Answered(connection) => return Some(connection),
        Probe::Broken => return None,
        Probe::NobodyListens => {}
    }
    std::fs::create_dir_all(&server.cache).ok()?;
    server_command(server).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().ok()?;
    let began = Instant::now();
    while began.elapsed() < SERVER_START_LIMIT {
        match server_probe(server) {
            Probe::Answered(connection) => return Some(connection),
            Probe::Broken => return None,
            Probe::NobodyListens => {}
        }
        if server_start_failed(server_unit_code(server), began.elapsed()) {
            return None;
        }
        std::thread::sleep(SERVER_POLL);
    }
    None
}

/// Asks the server for its store within `PROBE_LIMIT`. A thread asks, since a connect to a stopped server whose queue
/// is full waits without a limit of its own.
fn server_probe(server: &Server) -> Probe {
    let (sender, receiver) = mpsc::channel();
    let socket = server.socket.clone();
    std::thread::spawn(move || {
        let probe = match UnixStream::connect(socket) {
            Ok(connection) if server_answers(&connection).unwrap_or(false) => Probe::Answered(connection),
            Ok(_) => Probe::Broken,
            Err(_) => Probe::NobodyListens,
        };
        // The receiver is gone once the limit has passed.
        let _ = sender.send(probe);
    });
    receiver.recv_timeout(PROBE_LIMIT).unwrap_or(Probe::Broken)
}

fn server_answers(mut connection: &UnixStream) -> io::Result<bool> {
    connection.write_all(&HANDSHAKE_REQUEST)?;
    let answer = message_read(connection)?;
    Ok(answer.get(4..8) == Some(&HANDSHAKE_ANSWER))
}

fn server_unit(server: &Server) -> String {
    format!("project-nya-{}.service", server.name)
}

/// What `systemctl is-active` exits with for the server's unit.
fn server_unit_code(server: &Server) -> Option<i32> {
    let unit = server_unit(server);
    let status =
        Command::new("systemctl").args(["--user", "--quiet", "is-active", &unit]).stderr(Stdio::null()).status();
    status.ok()?.code()
}

/// Whether no server will come after `waited`: 0 is a unit that runs, 3 and 4 one that does not or is not known, which
/// a first wave of compiles sees while the first of them starts it. Anything else is a machine without the manager.
fn server_start_failed(unit_code: Option<i32>, waited: Duration) -> bool {
    match unit_code {
        Some(0) => false,
        Some(3 | 4) => waited >= UNIT_START_GRACE,
        _ => true,
    }
}

/// The server in the foreground of a unit of its own: started by sccache itself it would live in the `fence` of the
/// first build and die with it. `env -i` keeps the user manager's variables from it, which may name another store.
fn server_command(server: &Server) -> Command {
    let mut command = Command::new("systemd-run");
    command.args(["--user", "--quiet", "--collect", "--unit", &server_unit(server)]);
    for limit in SERVER_LIMITS {
        command.args(["--property", limit]);
    }
    command.args(["env", "-i", "SCCACHE_START_SERVER=1", "SCCACHE_NO_DAEMON=1", SERVER_MESSAGE_LIMIT]);
    for (name, value) in server_variables(server, &server.socket) {
        let mut setting = OsString::from(format!("{name}="));
        setting.push(value);
        command.arg(setting);
    }
    command.arg(&server.program);
    command
}

/// What the server and each compile are told: the disk is the only store, since `SCCACHE_CONF` takes the place of the
/// user's own configuration, which may name a remote one.
fn server_variables(server: &Server, socket: &Path) -> [(&'static str, OsString); 4] {
    [
        ("SCCACHE_CONF", server.configuration.clone().into()),
        ("SCCACHE_DIR", server.cache.clone().into()),
        ("SCCACHE_SERVER_UDS", socket.into()),
        ("SCCACHE_IDLE_TIMEOUT", SERVER_IDLE_SECONDS.into()),
    ]
}

/// What the compile wrote and its exit code, `None` when sccache failed and not the compile. sccache finds a socket of
/// this process in the server's place: it would start a server of its own, in the caller's `fence`, where the real one
/// has ended since, and wait without end for one that stopped answering. What it writes is held until it ends, so the
/// text of a failure of its own never mixes with the compiler's.
fn compile_through_cache(
    server: &Server,
    connection: UnixStream,
    words: &[OsString],
    directory: &Path,
) -> Option<Output> {
    let socket = server.socket.with_extension(format!("{}.sock", std::process::id()));
    // Left by a process of the same number that was killed.
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).ok()?;
    let relayed = socket.clone();
    // Ends with the conversation, or with this process when sccache never connects.
    std::thread::spawn(move || {
        if let Ok((client, _)) = listener.accept() {
            let _ = std::fs::remove_file(relayed);
            let _ = messages_relay(&client, &connection);
        }
    });
    // The key leaves out where the dependency's sources stand; the target directory is no part of it either.
    let output = sccache_command(server, &socket, words).env("SCCACHE_BASEDIRS", directory).output();
    let _ = std::fs::remove_file(socket);
    output.ok().filter(output_is_the_compilers)
}

/// Whether the compiler ended by itself and `output` is its own. sccache's failures exit 2, or 1 with a message; a
/// compiler that crashed or was killed runs again without the cache, to end with its own code or signal.
fn output_is_the_compilers(output: &Output) -> bool {
    match output.status.code() {
        Some(0) => true,
        Some(COMPILE_ERROR) => !output.stdout.starts_with(SCCACHE_MESSAGE),
        _ => false,
    }
}

/// Carries each request of sccache to the server and its one answer back, until either side ends or stalls.
fn messages_relay(mut client: &UnixStream, mut server: &UnixStream) -> io::Result<()> {
    server.set_read_timeout(Some(ANSWER_LIMIT))?;
    server.set_write_timeout(Some(ANSWER_LIMIT))?;
    loop {
        server.write_all(&message_read(client)?)?;
        client.write_all(&message_read(server)?)?;
    }
}

/// One message with its length before it.
fn message_read(mut stream: &UnixStream) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let mut message = length.to_vec();
    let length = u64::from(u32::from_be_bytes(length));
    let read = stream.take(length).read_to_end(&mut message)?;
    if read as u64 == length { Ok(message) } else { Err(io::ErrorKind::UnexpectedEof.into()) }
}

/// The pinned sccache with the project's own settings and none inherited.
fn sccache_command(server: &Server, socket: &Path, words: &[OsString]) -> Command {
    let mut command = Command::new(&server.program);
    command.args(words);
    for (name, _) in env::vars_os() {
        if name.as_encoded_bytes().starts_with(SCCACHE_VARIABLES.as_bytes()) {
            command.env_remove(name);
        }
    }
    command.envs(server_variables(server, socket));
    // The compile runs in this process's child and not in the server.
    command.env("SCCACHE_CLIENT_SIDE", "1");
    command.env("SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS", PATH_VARIABLES);
    // `CARGO_INCREMENTAL=1` is about the project's crates; without this sccache refuses every compile under it.
    command.env("SCCACHE_ALLOW_INCREMENTAL", "1");
    command
}

fn output_print(output: &Output) -> ExitCode {
    let written = io::stdout().write_all(&output.stdout).and_then(|()| io::stderr().write_all(&output.stderr));
    if output.status.success() && written.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn compiler_command(words: &[OsString]) -> Command {
    let mut command = Command::new(&words[0]);
    command.args(&words[1..]);
    command
}

/// Replaces this process by `command`, so that its exit code and signal are the command's own.
fn become_command(mut command: Command) -> ExitCode {
    let error: io::Error = command.exec();
    eprintln!("compiler-cache: {} does not start: {error}", command.get_program().to_string_lossy());
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<OsString> {
        line.split_whitespace().map(OsString::from).collect()
    }

    /// A server whose socket is `socket` and whose sccache is a shell, so that a test's words say what it does.
    fn server(socket: impl Into<PathBuf>) -> Server {
        Server {
            name: "sccache-0".to_owned(),
            program: "sh".into(),
            configuration: "/nix/sccache.toml".into(),
            socket: socket.into(),
            cache: "/cache/project-nya/sccache-0".into(),
        }
    }

    fn socket_new(name: &str) -> PathBuf {
        let socket = env::temp_dir().join(format!("nya-{}-{name}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        socket
    }

    /// What the wrapper takes from an sccache that runs `script`.
    fn compile_through(name: &str, script: &str) -> Option<Output> {
        let connection = UnixStream::pair().expect("the test's set-up holds").0;
        let words = ["-c".into(), script.into()];
        compile_through_cache(&server(socket_new(name)), connection, &words, Path::new("/"))
    }

    #[test]
    fn compile_is_shared_takes_the_dependencies_and_leaves_c_and_every_crate_of_a_checkout() {
        let shared = "/nix/bin/rustc --crate-name syn /registry/syn/src/lib.rs --crate-type lib --emit=metadata,link";
        assert!(compile_is_shared(&words(shared)));
        let direct = [
            "rustc -vV",
            "rustc - --crate-name ___ --print=file-names --crate-type lib",
            "rustc --crate-name frontend crates/frontend/src/lib.rs --crate-type lib -C incremental=/target",
            "rustc --crate-name frontend crates/frontend/src/lib.rs --crate-type lib",
            "clippy-driver rustc --crate-name frontend crates/frontend/src/lib.rs --crate-type lib",
            "rustc --crate-name salsa_macros /registry/salsa-macros/src/lib.rs --crate-type proc-macro",
            "rustc --crate-name build_script_build /registry/syn/build.rs --crate-type bin",
            "clang++ -O2 -c src/clang.cpp -o /target/clang.o",
        ];
        for line in direct {
            assert!(!compile_is_shared(&words(line)), "{line}");
        }
        // As cargo names the project's crates when it builds `fuzz/`, a workspace of its own.
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs");
        assert!(!compile_is_shared(&words(&format!("rustc --crate-name backend {source} --crate-type lib"))));
    }

    #[test]
    fn server_command_starts_a_unit_of_its_own_with_limits_and_no_inherited_variable() {
        let command = server_command(&server("/run/nya.sock"));
        let words: Vec<_> = command.get_args().map(|word| word.to_string_lossy().into_owned()).collect();
        assert_eq!(command.get_program(), "systemd-run");
        assert!(words.windows(2).any(|pair| pair == ["--unit", "project-nya-sccache-0.service"]), "{words:?}");
        assert!(words.contains(&"MemoryMax=2G".to_owned()) && !words.contains(&"--scope".to_owned()), "{words:?}");
        let environment = words.windows(2).position(|pair| pair == ["env", "-i"]).expect("the test's set-up holds");
        let (program, settings) = words[environment + 2..].split_last().expect("the test's set-up holds");
        assert_eq!(program, "sh");
        assert!(settings.iter().all(|setting| setting.starts_with(SCCACHE_VARIABLES)), "{words:?}");
        assert!(settings.contains(&"SCCACHE_MAX_FRAME_LENGTH=67108864".to_owned()), "{words:?}");
    }

    #[test]
    fn a_unit_not_running_yet_is_waited_for_and_a_missing_manager_is_not() {
        for unit_code in [3, 4] {
            assert!(!server_start_failed(Some(unit_code), Duration::ZERO));
            assert!(server_start_failed(Some(unit_code), UNIT_START_GRACE));
        }
        assert!(!server_start_failed(Some(0), UNIT_START_GRACE));
        assert!(server_start_failed(Some(1), Duration::ZERO));
        assert!(server_start_failed(None, Duration::ZERO));
    }

    /// The user's configuration may name a store elsewhere, so the project's takes its place in the server and in each
    /// compile.
    #[test]
    fn sccache_reads_the_projects_configuration_and_keeps_its_store_on_the_disk() {
        let server = server("/run/nya.sock");
        let command = sccache_command(&server, &server.socket, &words("rustc -vV"));
        let started = server_command(&server);
        let started: Vec<_> = started.get_args().map(|word| word.to_string_lossy().into_owned()).collect();
        for (name, value) in [
            ("SCCACHE_CONF", "/nix/sccache.toml"),
            ("SCCACHE_DIR", "/cache/project-nya/sccache-0"),
            ("SCCACHE_SERVER_UDS", "/run/nya.sock"),
        ] {
            assert!(command.get_envs().any(|(set, to)| set == name && to == Some(OsStr::new(value))), "{name}");
            assert!(started.contains(&format!("{name}={value}")), "{name}");
        }
    }

    #[test]
    fn a_compile_under_cargo_incremental_is_not_refused() {
        let server = server("/run/nya.sock");
        let command = sccache_command(&server, &server.socket, &words("rustc -vV"));
        let allowed = (OsStr::new("SCCACHE_ALLOW_INCREMENTAL"), Some(OsStr::new("1")));
        assert!(command.get_envs().any(|setting| setting == allowed));
    }

    #[test]
    fn server_reach_gives_up_on_a_server_that_closes_or_never_answers() {
        let closing = server(socket_new("closing"));
        let listener = UnixListener::bind(&closing.socket).expect("the test's set-up holds");
        let closed = std::thread::spawn(move || drop(listener.accept()));
        assert!(server_reach(&closing).is_none());
        closed.join().expect("the test's set-up holds");

        let silent = server(socket_new("silent"));
        let listener = UnixListener::bind(&silent.socket).expect("the test's set-up holds");
        let began = Instant::now();
        assert!(server_reach(&silent).is_none());
        assert!(began.elapsed() < PROBE_LIMIT * 2);
        drop(listener);
        for server in [closing, silent] {
            std::fs::remove_file(server.socket).expect("the test's set-up holds");
        }
    }

    #[test]
    fn a_compile_error_keeps_the_compilers_text_and_a_failure_of_sccache_gives_none() {
        let output = compile_through("refused", "echo printed; echo 'error: refused' >&2; exit 1")
            .expect("the test's set-up holds");
        assert_eq!(output.status.code(), Some(COMPILE_ERROR));
        assert_eq!((output.stdout.as_slice(), output.stderr.as_slice()), (&b"printed\n"[..], &b"error: refused\n"[..]));
        assert!(compile_through("compiled", "exit 0").is_some());
        assert!(compile_through("failed", "echo 'sccache: error: no answer' >&2; exit 2").is_none());
        assert!(compile_through("unread", "echo 'sccache: no such compiler'; exit 1").is_none());
        assert!(compile_through("killed", "kill -9 $$").is_none());
    }

    /// sccache starts a server where it finds no socket.
    #[test]
    fn sccache_always_finds_a_socket_and_leaves_none() {
        let script = "test -S \"$SCCACHE_SERVER_UDS\" && echo \"$SCCACHE_SERVER_UDS\"";
        let output = compile_through("socket", script).expect("the test's set-up holds");
        assert!(output.status.success());
        let socket = String::from_utf8(output.stdout).expect("the test's set-up holds");
        assert!(!Path::new(socket.trim_end()).exists(), "{socket}");
    }

    #[test]
    fn messages_relay_carries_each_message_and_ends_with_the_server() {
        let (client, client_side) = UnixStream::pair().expect("the test's set-up holds");
        let (server_side, server) = UnixStream::pair().expect("the test's set-up holds");
        let relay = std::thread::spawn(move || messages_relay(&client_side, &server_side).is_err());
        (&client).write_all(&HANDSHAKE_REQUEST).expect("the test's set-up holds");
        assert_eq!(message_read(&server).expect("the test's set-up holds"), HANDSHAKE_REQUEST);
        (&server).write_all(&[0, 0, 0, 1, 9]).expect("the test's set-up holds");
        assert_eq!(message_read(&client).expect("the test's set-up holds"), [0, 0, 0, 1, 9]);
        drop(server);
        (&client).write_all(&HANDSHAKE_REQUEST).expect("the test's set-up holds");
        assert!(relay.join().expect("the test's set-up holds"));
        assert!(message_read(&client).is_err());
    }
}
