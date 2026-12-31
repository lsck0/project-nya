//! The Neovim plugin, R-402: `nvim --headless --clean` with only `editors/nvim/` of the checkout on its runtime path,
//! `nya` from `NYA_BIN`. A probe loaded before the plugin records every process it spawns, every request it sends the
//! language server and every diagnostics publish it receives; each case's Lua body returns its findings as JSON.

#[path = "process.rs"]
#[allow(dead_code, reason = "this target starts its processes itself, not through `cli::run`")]
mod process;

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use harness::jobs::{ThreadExecutor, map};
use harness::sim::{Platform, ProcessCommand, ProcessOutput, files_remove};

const NEOVIM_VERSION: &str = "0.13.0";
const BUDGETS_PATH: &str = "benches/budgets.toml";
const PLUGIN_DIRECTORY: &str = "editors/nvim";
const QUERY_DIRECTORY: &str = "editors/nvim/queries/nya";
const PARSER_PATH: &str = "editors/nvim/parser/nya.so";
const GRAMMAR_MANIFEST_PATH: &str = "editors/tree-sitter-nya/tree-sitter.json";
const GRAMMAR_QUERY_DIRECTORY: &str = "editors/tree-sitter-nya/queries";
const GRAMMAR_SOURCE_DIRECTORY: &str = "editors/tree-sitter-nya/src";
const HIGHLIGHTS_FROM_GRAMMAR: &str = "../nvim/queries/nya/highlights.scm";
const CASE_DIRECTORY: &str = "target/editors";
/// The most runs of `nya check` at once: each holds some hundred megabytes, and the gate's `fence` has 16 GB.
const CHECKS_MAX: usize = 16;
const HELLO_PATH: &str = "examples/hello/main.nl";
const NYA_EXTENSIONS: &[&str] = &["nl", "ni", "nc"];
/// The four queries of the plugin, sorted; `textobjects` is the name the plugin's text objects read.
const QUERY_FILES: &[&str] = &["folds.scm", "highlights.scm", "injections.scm", "textobjects.scm"];
/// The languages a prefixed literal or an `asm` block injects, from the plugin's static list.
const INJECTED_LANGUAGES: &[&str] = &["asm", "html", "re", "sql"];
/// A literal prefix off the static list, whose parser is installed in the after phase and still never injects.
const UNLISTED_LANGUAGE: &str = "toml";
/// Before every `:Nya parser` the newer of the two mtimes is now, the older this.
const LONG_AGO: &str = "@1000000000";

/// Hello as `nya format` writes it, four spaces, R-004.
const HELLO_FORMATTED: &str =
    "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.println(\"hello, world\");\n};\n";
/// Hello with its body unindented, which format on save indents.
const HELLO_UNFORMATTED: &str =
    "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\nio.println(\"hello, world\");\n};\n";
/// A program that waits ten minutes, so `nya watch` has a live program to patch.
const WAITING: &str = "scope main;\n\n@c_import(.{ library = \"c\" })\nconst sleep: fn(seconds: u32) -> u32;\n\n\
                       const main := fn() {\n    sleep(600);\n};\n";
/// The same body edited, so its save is a revision.
const WAITING_EDITED: &str = "scope main;\n\n@c_import(.{ library = \"c\" })\nconst sleep: fn(seconds: u32) -> u32;\n\n\
                              const main := fn() {\n    sleep(601);\n};\n";
/// The same program naming a local that does not exist: one error on line 7.
const WAITING_BROKEN: &str = "scope main;\n\n@c_import(.{ library = \"c\" })\nconst sleep: fn(seconds: u32) -> u32;\n\n\
                              const main := fn() {\n    sleep(seconds_missing);\n};\n";
/// Prefixed literals injecting `sql`, `html` and `re`, R-195, an f-string hole, R-281, an `asm` block, R-241, and a
/// `toml` literal, whose name is not on the static list, one per line from row 3, 0-based. A parse-only fixture: its
/// syntax is valid nya, but the literals' modules are not imported, since the grammar reads no imports and the
/// injections must show without them, so `nya check` would report each prefix as unresolved.
const INJECTED: &str = "scope main;\n\nconst page := fn(after: u64) {\n    \
                        let query := sql\"select id from todos where id > {after}\";\n    \
                        let markup := html\"<p>{after}</p>\";\n    \
                        let pattern := re\"[a-z]+\";\n    \
                        let message := f\"after {after}\";\n    \
                        let (low, high) := asm(.x86_64)[out low: u32 = eax, out high: u32 = edx] { \"rdtsc\" };\n    \
                        let table := toml\"a = 1\";\n};\n";
/// Two functions; the text object tests delete from inside the first body.
const TWO_FUNCTIONS: &str = "scope main;\n\nconst first := fn() -> u32 {\n    return 1;\n};\n\n\
                             const second := fn() -> u32 {\n    return 2;\n};\n";
/// What remains of `TWO_FUNCTIONS` after deleting `af` in the first body, each line trimmed and the lines joined, so
/// blank lines and the deletion's leftover line breaks drop out.
const SECOND_ONLY: &str = "scope main;const second := fn() -> u32 {return 2;};";
/// What remains of `TWO_FUNCTIONS` after deleting `if` in the first body, joined the same way.
const FIRST_EMPTIED: &str = "scope main;const first := fn() -> u32 {};const second := fn() -> u32 {return 2;};";

/// Loaded through `--cmd` before the plugin, so nothing the plugin does at load time escapes it.
const PROBE: &str = r##"
-- Longer than the slowest wait of a body, the 600 s of the parser build.
local WATCHDOG_MILLISECONDS = 900000

probe = {
  spawns = {},
  requests = {},
  published = {},
  added = {},
  offers = {},
  root = os.getenv('NYA_TEST_ROOT'),
  case = os.getenv('NYA_TEST_CASE'),
}

-- Every registration of a parser, with the Lua source that made it.
local language_add = vim.treesitter.language.add
vim.treesitter.language.add = function(language, options)
  table.insert(probe.added, {
    language = language,
    path = options and options.path and vim.fs.normalize(options.path) or vim.NIL,
    source = debug.getinfo(2, 'S').source,
  })
  return language_add(language, options)
end

-- Every message and prompt the plugin shows; each prompt is declined.
local function offer_record(kind, text)
  table.insert(probe.offers, { kind = kind, text = tostring(text) })
end
local notify = vim.notify
vim.notify = function(message, level, options)
  offer_record('notify', message)
  return notify(message, level, options)
end
local echo = vim.api.nvim_echo
vim.api.nvim_echo = function(chunks, history, options)
  local texts = {}
  for _, chunk in ipairs(chunks) do
    table.insert(texts, chunk[1])
  end
  offer_record('echo', table.concat(texts))
  return echo(chunks, history, options)
end
vim.ui.select = function(items, options, on_choice)
  local texts = { options and options.prompt or '' }
  for _, item in ipairs(items) do
    table.insert(texts, options and options.format_item and options.format_item(item) or tostring(item))
  end
  offer_record('select', table.concat(texts, '\n'))
  on_choice(nil, nil)
end
vim.ui.input = function(options, on_confirm)
  offer_record('input', options and options.prompt or '')
  on_confirm(nil)
end
vim.fn.confirm = function(message, choices)
  offer_record('confirm', tostring(message) .. '\n' .. tostring(choices or ''))
  return 0
end

local function spawn_record(argv)
  local entry = { argv = argv, exited = false }
  table.insert(probe.spawns, entry)
  return entry
end

local spawn = vim.uv.spawn
vim.uv.spawn = function(path, options, on_exit)
  local argv = { path }
  vim.list_extend(argv, options and options.args or {})
  local entry = spawn_record(argv)
  return spawn(path, options, function(...)
    entry.exited = true
    if on_exit then
      return on_exit(...)
    end
  end)
end

local jobstart = vim.fn.jobstart
vim.fn.jobstart = function(command, options)
  local argv = type(command) == 'string' and vim.split(command, '%s+', { trimempty = true }) or vim.deepcopy(command)
  local entry = spawn_record(argv)
  options = options or {}
  local on_exit = options.on_exit
  options.on_exit = function(...)
    entry.exited = true
    if on_exit then
      return on_exit(...)
    end
  end
  return jobstart(command, options)
end

for _, name in ipairs({ 'system', 'systemlist' }) do
  local original = vim.fn[name]
  vim.fn[name] = function(command, ...)
    local argv = type(command) == 'string' and vim.split(command, '%s+', { trimempty = true }) or vim.deepcopy(command)
    local entry = spawn_record(argv)
    local result = original(command, ...)
    entry.exited = true
    return result
  end
end

vim.api.nvim_create_autocmd('LspRequest', {
  callback = function(event)
    local request = event.data.request
    if request.type == 'pending' then
      table.insert(probe.requests, { buffer = event.buf, method = request.method })
    end
  end,
})

local publish = vim.lsp.handlers['textDocument/publishDiagnostics']
vim.lsp.handlers['textDocument/publishDiagnostics'] = function(error, result, context, config)
  probe.published[vim.fs.normalize(vim.uri_to_fname(result.uri))] = true
  return publish(error, result, context, config)
end

-- Every spawn of `program` whose first argument is `command`.
function probe.spawned(program, command)
  local found = {}
  for _, entry in ipairs(probe.spawns) do
    if vim.fs.basename(entry.argv[1]) == program and entry.argv[2] == command then
      table.insert(found, entry)
    end
  end
  return found
end

function probe.requested(buffer, prefix)
  for _, request in ipairs(probe.requests) do
    if request.buffer == buffer and vim.startswith(request.method, prefix) then
      return true
    end
  end
  return false
end

function probe.wait(milliseconds, condition, what)
  if not vim.wait(milliseconds, condition, 10) then
    error('timed out after ' .. milliseconds .. ' ms waiting for ' .. what, 2)
  end
end

function probe.client(buffer)
  probe.wait(60000, function()
    return #vim.lsp.get_clients({ bufnr = buffer }) > 0
  end, 'a language server client on buffer ' .. buffer)
  return vim.lsp.get_clients({ bufnr = buffer })[1]
end

function probe.quickfix()
  local items = {}
  for _, item in ipairs(vim.fn.getqflist()) do
    table.insert(items, {
      file = vim.fs.normalize(vim.api.nvim_buf_get_name(item.bufnr)),
      line = item.lnum,
      column = item.col,
      text = item.text,
    })
  end
  return items
end

-- The shown messages and prompts that offer `:Nya parser`, the message history included, so an `:echomsg` or
-- `nvim_err_writeln` offer is seen too.
function probe.parser_offers()
  local found = {}
  local shown = vim.deepcopy(probe.offers)
  local history = vim.api.nvim_exec2('messages', { output = true }).output
  for _, line in ipairs(vim.split(history, '\n', { trimempty = true })) do
    table.insert(shown, { kind = 'messages', text = line })
  end
  for _, offer in ipairs(shown) do
    if offer.text:find(':Nya parser', 1, true) then
      table.insert(found, offer)
    end
  end
  return found
end

-- Writes the case's one JSON value, the body's result or its error, which a value that JSON cannot hold is too.
local function result_write(result)
  local encoded, text = pcall(vim.json.encode, result)
  if not encoded then
    text = vim.json.encode({ error = 'the result is no JSON value: ' .. tostring(text) })
  end
  local file = assert(io.open(os.getenv('NYA_TEST_RESULT'), 'w'))
  file:write(text)
  file:close()
end

-- Ends the run with an error that the test reports, where a body that never returns would leave it waiting for good.
local watchdog = assert(vim.uv.new_timer())
watchdog:start(WATCHDOG_MILLISECONDS, 0, function()
  result_write({ error = 'the body did not end within ' .. WATCHDOG_MILLISECONDS .. ' ms' })
  os.exit(1, true)
end)

-- Runs `body`, writes what it returns or the error it raised, and quits whatever happened: an error that left the
-- command line would stop Neovim at a prompt that headless nobody answers.
function probe.run(body)
  local ok, result = xpcall(body, debug.traceback)
  result_write(ok and result or { error = result })
  watchdog:stop()
  vim.cmd('qall!')
end
"##;

const PARSER_BODY: &str = r##"
probe.run(function()
  vim.cmd('Nya parser')
  -- Only the plugin's own registrations; core Neovim's lookups and this body's are left out.
  local plugin = vim.fs.normalize(os.getenv('NYA_TEST_PLUGIN')) .. '/'
  local function plugin_added()
    local added = {}
    for _, call in ipairs(probe.added) do
      if vim.startswith(call.source, '@') and vim.startswith(vim.fs.normalize(call.source:sub(2)), plugin) then
        table.insert(added, { language = call.language, path = call.path })
      end
    end
    return added
  end
  -- The build, then the plugin's registration, which may run later in the build's exit callback.
  probe.wait(600000, function()
    local builds = probe.spawned('tree-sitter', 'build')
    return #builds > 0 and builds[#builds].exited and #plugin_added() > 0
  end, ':Nya parser to run tree-sitter build and register the library')
  local added = plugin_added()
  vim.cmd.edit(probe.root .. '/examples/hello/main.nl')
  local root = vim.treesitter.get_parser(0, 'nya'):parse()[1]:root()
  return {
    generate = #probe.spawned('tree-sitter', 'generate'),
    build = #probe.spawned('tree-sitter', 'build'),
    added = added,
    root = root:type(),
    error_node = root:has_error(),
  }
end)
"##;

const FILETYPE_BODY: &str = r##"
probe.run(function()
  local matched, edited = {}, {}
  for _, extension in ipairs({ 'nl', 'ni', 'nc' }) do
    matched[extension] = vim.filetype.match({ filename = 'probe.' .. extension })
    vim.cmd.edit(probe.case .. '/probe.' .. extension)
    edited[extension] = vim.bo.filetype
  end
  return { matched = matched, edited = edited }
end)
"##;

const QUERIES_BODY: &str = r##"
probe.run(function()
  vim.cmd.edit(probe.root .. '/examples/hello/main.nl')
  local buffer = vim.api.nvim_get_current_buf()
  local files, loaded = {}, {}
  for _, name in ipairs({ 'highlights', 'injections', 'folds', 'textobjects', 'indents', 'locals' }) do
    files[name] = vim.tbl_map(vim.fs.normalize, vim.treesitter.query.get_files('nya', name))
    loaded[name] = vim.treesitter.query.get('nya', name) ~= nil
  end
  return {
    filetype = vim.bo.filetype,
    foldexpr = vim.wo.foldexpr,
    highlighted = vim.treesitter.highlighter.active[buffer] ~= nil,
    files = files,
    loaded = loaded,
  }
end)
"##;

const INJECTIONS_BODY: &str = r##"
probe.run(function()
  -- Each injected language to its regions, as 0-based row and text.
  local function injected(path)
    vim.cmd.edit(path)
    local buffer = vim.api.nvim_get_current_buf()
    local parser = vim.treesitter.get_parser(buffer, 'nya')
    parser:parse(true)
    local found = {}
    for language, child in pairs(parser:children()) do
      local regions = {}
      for _, region in ipairs(child:included_regions()) do
        for _, range in ipairs(region) do
          local start_row, start_column, end_row, end_column = range[1], range[2], range[#range - 2], range[#range - 1]
          if #range == 4 then
            end_row, end_column = range[3], range[4]
          end
          local text = vim.api.nvim_buf_get_text(buffer, start_row, start_column, end_row, end_column, {})
          table.insert(regions, { row = start_row, text = table.concat(text, '\n') })
        end
      end
      found[language] = regions
    end
    return found
  end
  local before = injected(probe.case .. '/before/main.nl')
  -- The nya library stands in for each injected language's parser, which is all an injection needs to show, and
  -- for `toml`'s, off the static list, which must still show none.
  local library = probe.root .. '/editors/nvim/parser/nya.so'
  for _, language in ipairs({ 'sql', 'html', 're', 'asm', 'toml' }) do
    assert(vim.treesitter.language.add(language, { path = library, symbol_name = 'nya' }))
  end
  local after = injected(probe.case .. '/after/main.nl')
  return { before = before, after = after }
end)
"##;

/// Whether hints are on in a nya buffer, and what the server was told of them, `NYA_TEST_HINTS` being the setting.
const HINTS_BODY: &str = r##"
probe.run(function()
  vim.g.nya_hints = vim.json.decode(vim.env.NYA_TEST_HINTS)
  vim.cmd.edit(probe.root .. '/examples/hello/main.nl')
  local buffer = vim.api.nvim_get_current_buf()
  local client = probe.client(buffer)
  return {
    enabled = vim.lsp.inlay_hint.is_enabled({ bufnr = buffer }),
    told = client.config.init_options or vim.NIL,
  }
end)
"##;

const LSP_BODY: &str = r##"
probe.run(function()
  vim.cmd.edit(probe.root .. '/examples/hello/main.nl')
  local buffer = vim.api.nvim_get_current_buf()
  local client = probe.client(buffer)
  probe.wait(60000, function()
    return probe.requested(buffer, 'textDocument/semanticTokens/')
  end, 'a semantic tokens request')
  local configured = vim.lsp.config[client.name]
  -- The plugin's `cmd` is a function that starts `nya lsp` and keeps the tail of its standard error, so the command
  -- is what was spawned, and the configuration holds the very function the client runs.
  local spawned = {}
  for _, entry in ipairs(probe.spawned('nya', 'lsp')) do
    table.insert(spawned, entry.argv)
  end
  local command = spawned[1] or vim.NIL
  return {
    clients = #vim.lsp.get_clients({ bufnr = buffer }),
    command = command,
    configured = configured ~= nil and configured.cmd == client.config.cmd and command or vim.NIL,
    semantic_tokens = vim.lsp.semantic_tokens.is_enabled({ bufnr = buffer, client_id = client.id }),
    spawned = spawned,
  }
end)
"##;

/// The item `NYA_TEST_NAME` of the scope `NYA_TEST_SCOPE` behind `NYA_TEST_WRITTEN`, accepted, and the buffer after it.
/// Asked again while the server still fills its index, as a completing editor does with each letter.
const COMPLETION_BODY: &str = r##"
probe.run(function()
  vim.cmd.edit(probe.case .. '/main.nl')
  local buffer = vim.api.nvim_get_current_buf()
  local client = probe.client(buffer)
  local written = vim.env.NYA_TEST_WRITTEN
  local row = vim.fn.search(written) - 1
  local column = vim.fn.getline(row + 1):find(written, 1, true) - 1 + #written
  local item
  probe.wait(60000, function()
    local answer = client:request_sync('textDocument/completion', {
      textDocument = vim.lsp.util.make_text_document_params(buffer),
      position = { line = row, character = column },
    }, 10000, buffer)
    for _, offered in ipairs(answer and answer.result and answer.result.items or {}) do
      local scope = offered.labelDetails and offered.labelDetails.description
      if offered.label == vim.env.NYA_TEST_NAME and scope == vim.env.NYA_TEST_SCOPE then
        item = offered
        return true
      end
    end
    return false
  end, vim.env.NYA_TEST_NAME .. ' among the completions')
  local edits = vim.list_extend({ item.textEdit }, item.additionalTextEdits or {})
  vim.lsp.util.apply_text_edits(edits, buffer, client.offset_encoding)
  return { text = table.concat(vim.api.nvim_buf_get_lines(buffer, 0, -1, true), '\n') .. '\n' }
end)
"##;

const FORMAT_BODY: &str = r##"
probe.run(function()
  vim.cmd.edit(probe.case .. '/main.nl')
  local buffer = vim.api.nvim_get_current_buf()
  probe.client(buffer)
  local before = #probe.spawns
  vim.cmd.write()
  probe.wait(60000, function()
    return probe.requested(buffer, 'textDocument/formatting')
  end, 'a formatting request')
  local during = {}
  for index = before + 1, #probe.spawns do
    table.insert(during, table.concat(probe.spawns[index].argv, ' '))
  end
  return { spawned = during, modified = vim.bo.modified }
end)
"##;

const COMMAND_BODY: &str = r##"
probe.run(function()
  local command = os.getenv('NYA_TEST_COMMAND')
  local expected = tonumber(os.getenv('NYA_TEST_EXPECTED'))
  vim.cmd.edit(probe.case .. '/main.nl')
  vim.cmd('Nya ' .. command)
  probe.wait(120000, function()
    local runs = probe.spawned('nya', command)
    return #runs == 1 and runs[1].exited and #vim.fn.getqflist() == expected
  end, 'the quickfix list of nya ' .. command)
  return { argv = probe.spawned('nya', command)[1].argv, items = probe.quickfix() }
end)
"##;

const OFFER_BODY: &str = r##"
probe.run(function()
  vim.cmd.edit(probe.root .. '/examples/hello/main.nl')
  vim.wait(5000, function()
    return #probe.parser_offers() > 0
  end, 10)
  local texts = {}
  for _, offer in ipairs(probe.parser_offers()) do
    table.insert(texts, offer.kind .. ': ' .. offer.text)
  end
  return {
    filetype = vim.bo.filetype,
    offers = texts,
    generate = #probe.spawned('tree-sitter', 'generate'),
    build = #probe.spawned('tree-sitter', 'build'),
  }
end)
"##;

const TEXT_OBJECT_BODY: &str = r##"
probe.run(function()
  vim.cmd.edit(probe.case .. '/main.nl')
  vim.api.nvim_win_set_cursor(0, { 4, 4 })
  -- Keys typed as a user types them, so the plugin's mappings apply.
  vim.api.nvim_feedkeys(os.getenv('NYA_TEST_KEYS'), 'xt', false)
  return {
    filetype = vim.bo.filetype,
    files = vim.tbl_map(vim.fs.normalize, vim.treesitter.query.get_files('nya', 'textobjects')),
    lines = vim.api.nvim_buf_get_lines(0, 0, -1, false),
  }
end)
"##;

const WATCH_BODY: &str = r##"
probe.run(function()
  local path = probe.case .. '/main.nl'
  local broken = vim.fn.readfile(probe.case .. '/broken/main.nl')
  local edited = vim.fn.readfile(probe.case .. '/edited/main.nl')
  local line = tonumber(os.getenv('NYA_TEST_LINE'))
  local message = os.getenv('NYA_TEST_MESSAGE')
  local function broken_listed()
    for _, item in ipairs(probe.quickfix()) do
      if item.file == path and item.line == line and item.text:find(message, 1, true) then
        return true
      end
    end
    return false
  end
  -- Saves repeat each second until the running watch has seen one; written around the plugin, so no format on save.
  local function save_until(lines, condition, what)
    for _ = 1, 120 do
      vim.fn.writefile(lines, path)
      if vim.wait(1000, condition, 10) then
        return
      end
    end
    error('timed out waiting for ' .. what)
  end
  -- Saves land outside the buffer, so it reloads them rather than asking.
  vim.o.autoread = true
  vim.cmd.edit(path)
  vim.cmd('Nya watch')
  probe.wait(60000, function()
    return #probe.spawned('nya', 'watch') == 1
  end, 'nya watch to start')
  save_until(broken, broken_listed, 'the broken save in the quickfix list')
  save_until(edited, function()
    return not broken_listed()
  end, 'the next watch event to replace the quickfix list')
  return { argv = probe.spawned('nya', 'watch')[1].argv, running = not probe.spawned('nya', 'watch')[1].exited }
end)
"##;

const EVERY_FILE_BODY: &str = r##"
probe.run(function()
  local expected = vim.json.decode(table.concat(vim.fn.readfile(probe.case .. '/expected.json'), '\n'))
  local files = {}
  for path, count in pairs(expected) do
    vim.cmd.edit(path)
    local buffer = vim.api.nvim_get_current_buf()
    local root = vim.treesitter.get_parser(buffer, 'nya'):parse()[1]:root()
    probe.client(buffer)
    probe.wait(120000, function()
      return probe.published[path] ~= nil and #vim.diagnostic.get(buffer) == count
    end, 'the diagnostics of ' .. path)
    local diagnostics = {}
    for _, diagnostic in ipairs(vim.diagnostic.get(buffer)) do
      table.insert(diagnostics, {
        line = diagnostic.lnum + 1,
        column = diagnostic.col + 1,
        code = diagnostic.code ~= nil and tostring(diagnostic.code) or vim.NIL,
        message = diagnostic.message,
      })
    end
    files[path] = { filetype = vim.bo.filetype, error_node = root:has_error(), diagnostics = diagnostics }
  end
  return files
end)
"##;

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// The checkout's root, the test's working directory.
fn checkout(platform: &Platform) -> PathBuf {
    platform.environment.current_directory().expect("the working directory is the checkout")
}

/// The built `nya` that `cargo xtask ci` exports, absolute.
fn nya_bin(platform: &Platform) -> PathBuf {
    let path = PathBuf::from(
        platform
            .environment
            .variable("NYA_BIN")
            .expect("NYA_BIN is unset: `cargo xtask test editors` builds nya and sets it"),
    );
    if path.is_absolute() { path } else { checkout(platform).join(path) }
}

fn process_run(
    platform: &Platform,
    program: &Path,
    words: &[&str],
    environment: Vec<(String, String)>,
) -> ProcessOutput {
    platform
        .processes
        .run(&process::core_limited(&ProcessCommand {
            program: program.to_owned(),
            arguments: arguments(words),
            directory: Some(checkout(platform)),
            environment,
        }))
        .unwrap_or_else(|error| panic!("{} runs: {error}", program.display()))
}

/// The environment every spawned tool sees: `nya` first on `PATH`, and the checkout's `lib/`.
fn tool_environment(platform: &Platform) -> Vec<(String, String)> {
    let nya_directory = nya_bin(platform).parent().expect("NYA_BIN has a directory").to_owned();
    let path = platform.environment.variable("PATH").unwrap_or_default();
    vec![
        ("PATH".to_owned(), format!("{}:{path}", nya_directory.display())),
        ("NYA_LIB".to_owned(), checkout(platform).join("lib").display().to_string()),
    ]
}

/// A case's own directory under `target/editors/`, absolute.
fn case_directory(platform: &Platform, case: &str) -> PathBuf {
    checkout(platform).join(CASE_DIRECTORY).join(case)
}

fn file_write(platform: &Platform, path: &Path, text: &str) {
    platform.files.write(path, text.as_bytes()).unwrap_or_else(|error| panic!("{} writes: {error}", path.display()));
}

fn file_text(platform: &Platform, path: &Path) -> String {
    let bytes = platform.files.read(path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
    String::from_utf8(bytes).expect("the file is UTF-8")
}

/// Runs `body` in `nvim --headless --clean` with the probe loaded first and only the checkout's plugin on the runtime
/// path, and returns what the body returned.
fn neovim_run(platform: &Platform, case: &str, body: &str, variables: &[(&str, String)]) -> serde_json::Value {
    neovim_run_from(platform, &checkout(platform).join(PLUGIN_DIRECTORY), case, body, variables)
}

/// `neovim_run` with the plugin at `plugin` on the runtime path, a copy of the checkout's for a case that changes it.
fn neovim_run_from(
    platform: &Platform,
    plugin: &Path,
    case: &str,
    body: &str,
    variables: &[(&str, String)],
) -> serde_json::Value {
    let directory = case_directory(platform, case);
    let probe_path = directory.join("probe.lua");
    let body_path = directory.join("body.lua");
    let result_path = directory.join("result.json");
    file_write(platform, &probe_path, PROBE);
    file_write(platform, &body_path, body);
    if platform.files.exists(&result_path) {
        platform.files.remove_file(&result_path).expect("the last result is removed");
    }
    // Several cases open one file at once, and in one state directory they would fight over its swap file.
    let state_directory = directory.join("state");
    files_remove(&*platform.files, &state_directory).expect("the last run's state is removed");
    let mut environment = tool_environment(platform);
    environment.push(("XDG_STATE_HOME".to_owned(), state_directory.display().to_string()));
    environment.push(("NYA_TEST_ROOT".to_owned(), checkout(platform).display().to_string()));
    environment.push(("NYA_TEST_CASE".to_owned(), directory.display().to_string()));
    environment.push(("NYA_TEST_RESULT".to_owned(), result_path.display().to_string()));
    environment.push(("NYA_TEST_PLUGIN".to_owned(), plugin.display().to_string()));
    environment.extend(variables.iter().map(|(name, value)| ((*name).to_owned(), value.clone())));
    let probe_command = format!("luafile {}", probe_path.display());
    let runtime_command = format!("set rtp^={}", plugin.display());
    let body_command = format!("luafile {}", body_path.display());
    let output = process_run(
        platform,
        Path::new("nvim"),
        &["--headless", "--clean", "--cmd", &probe_command, "--cmd", &runtime_command, "-c", &body_command],
        environment,
    );
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    // The result first: a probe that stopped itself, its watchdog, exits 1 and has written why.
    let written = platform.files.exists(&result_path).then(|| file_text(platform, &result_path));
    let result: Option<serde_json::Value> = written.and_then(|text| serde_json::from_str(&text).ok());
    if let Some(error) = result.as_ref().and_then(|result| result.get("error")) {
        panic!("case {case} fails in nvim (exit {:?}): {error}", output.code);
    }
    assert_eq!(output.code, Some(0), "nvim exits 0 in case {case}: {stderr}");
    result.expect("the probe writes one JSON value")
}

/// `:Nya parser` run once per test binary into the checkout's `editors/nvim/parser/nya.so`, from no library.
fn parser_built() -> &'static serde_json::Value {
    static BUILT: OnceLock<serde_json::Value> = OnceLock::new();
    BUILT.get_or_init(|| {
        let platform = Platform::real();
        let library = checkout(&platform).join(PARSER_PATH);
        if platform.files.exists(&library) {
            platform.files.remove_file(&library).expect("the last parser library is removed");
        }
        neovim_run(&platform, "parser", PARSER_BODY, &[])
    })
}

/// A JSON list of strings, which `vim.json` writes as `{}` when empty.
fn strings(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::Array(items) => {
            items.iter().map(|item| item.as_str().expect("a list of strings").to_owned()).collect()
        }
        serde_json::Value::Object(fields) if fields.is_empty() => Vec::new(),
        other => panic!("not a list of strings: {other}"),
    }
}

/// Whether `argv` passes `-format json`, R-336.
fn format_json(argv: &[String]) -> bool {
    argv.windows(2).any(|pair| pair[0] == "-format" && pair[1] == "json")
}

/// `nya <command> <path> -format json`'s diagnostic events.
fn command_diagnostics(platform: &Platform, command: &str, path: &Path) -> Vec<serde_json::Value> {
    let path_text = path.display().to_string();
    let output = process_run(
        platform,
        &nya_bin(platform),
        &[command, &path_text, "-format", "json"],
        tool_environment(platform),
    );
    String::from_utf8(output.stdout)
        .expect("json lines are UTF-8")
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("every line is one JSON event"))
        .filter(|event| event["event"] == "diagnostic")
        .collect()
}

/// The diagnostic events of `nya check` over each file, in the files' order, `CHECKS_MAX` runs at once at most.
fn files_check(platform: &Platform, paths: &[PathBuf]) -> Vec<Vec<serde_json::Value>> {
    let executor = ThreadExecutor::new(platform.environment.thread_count().min(CHECKS_MAX));
    let platform = platform.clone();
    let check = move |path: PathBuf| command_diagnostics(&platform, "check", &path);
    let checked = map(&executor, paths.to_vec(), Arc::new(check));
    checked
        .into_iter()
        .zip(paths)
        .map(|(diagnostics, path)| {
            diagnostics.unwrap_or_else(|panic| panic!("nya check {}: {}", path.display(), panic.message))
        })
        .collect()
}

/// A diagnostic event's primary span.
fn primary_span(diagnostic: &serde_json::Value) -> &serde_json::Value {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic has spans");
    spans.iter().find(|span| span["primary"] == true).expect("a diagnostic has a primary span")
}

/// A diagnostic as line, column, code and message, the fields the plugin's and the CLI's share.
fn diagnostic_key(line: u64, column: u64, code: &serde_json::Value, message: &str) -> (u64, u64, String, String) {
    (line, column, code.as_str().unwrap_or_default().to_owned(), message.to_owned())
}

/// A JSON list of `{ row, text }` regions, which `vim.json` writes as `{}` when empty.
fn regions(value: &serde_json::Value) -> Vec<(u64, String)> {
    match value {
        serde_json::Value::Array(items) => items
            .iter()
            .map(|item| {
                let row = item["row"].as_u64().expect("a region has a row");
                (row, item["text"].as_str().expect("a region has text").to_owned())
            })
            .collect(),
        serde_json::Value::Object(fields) if fields.is_empty() => Vec::new(),
        serde_json::Value::Null => Vec::new(),
        other => panic!("not a list of regions: {other}"),
    }
}

/// A fresh copy of the checkout's `editors/` in the case's directory, for a case that changes the plugin's library or
/// grammar; returns the copy's plugin directory.
fn plugin_copy(platform: &Platform, case: &str) -> PathBuf {
    let directory = case_directory(platform, case);
    let directory_text = directory.display().to_string();
    let copy_text = directory.join("editors").display().to_string();
    let source_text = checkout(platform).join("editors").display().to_string();
    for words in [vec!["rm", "-rf", copy_text.as_str()], vec!["mkdir", "-p", directory_text.as_str()]] {
        let output = process_run(platform, Path::new(words[0]), &words[1..], Vec::new());
        assert_eq!(output.code, Some(0), "{words:?} exits 0");
    }
    let output = process_run(platform, Path::new("cp"), &["-r", &source_text, &directory_text], Vec::new());
    assert_eq!(output.code, Some(0), "editors/ copies");
    directory.join(PLUGIN_DIRECTORY)
}

/// Sets a file's mtime long before any build, so the other of a library and its grammar is newer.
fn mtime_set_long_ago(platform: &Platform, path: &Path) {
    let path_text = path.display().to_string();
    let output = process_run(platform, Path::new("touch"), &["-d", LONG_AGO, &path_text], Vec::new());
    assert_eq!(output.code, Some(0), "{path_text} gets an old mtime");
}

/// `:Nya <command>`, with no argument, in a buffer of a broken program runs `nya <command>` with `-format json` and
/// the buffer's path, and its quickfix items are the CLI's diagnostic events, in order.
fn quickfix_equals_events(command: &str) {
    parser_built();
    let platform = Platform::real();
    let case = format!("command_{command}");
    let path = case_directory(&platform, &case).join("main.nl");
    file_write(&platform, &path, WAITING_BROKEN);
    let diagnostics = command_diagnostics(&platform, command, &path);
    assert!(!diagnostics.is_empty(), "nya {command} reports the broken program's diagnostic");
    let variables = [("NYA_TEST_COMMAND", command.to_owned()), ("NYA_TEST_EXPECTED", diagnostics.len().to_string())];
    let result = neovim_run(&platform, &case, COMMAND_BODY, &variables);
    let argv = strings(&result["argv"]);
    let path_text = path.display().to_string();
    assert_eq!(argv.get(1).map(String::as_str), Some(command), "`:Nya {command}` runs nya {command}: {argv:?}");
    assert!(format_json(&argv), "nya {command} runs with -format json: {argv:?}");
    assert!(argv.contains(&path_text), "nya {command} is given the current buffer's path: {argv:?}");
    let items = result["items"].as_array().expect("the quickfix items");
    assert_eq!(items.len(), diagnostics.len(), "nya {command}: one item per diagnostic event");
    for (item, diagnostic) in items.iter().zip(&diagnostics) {
        let span = primary_span(diagnostic);
        assert_eq!(item["file"], path_text.as_str());
        assert_eq!(item["line"], span["line"], "nya {command}: the item's line is the event's: {item} {diagnostic}");
        assert_eq!(item["column"], span["column"], "nya {command}: the item's column is the event's: {item}");
        let message = diagnostic["message"].as_str().expect("a diagnostic has a message");
        let text = item["text"].as_str().expect("an item has text");
        assert!(text.contains(message), "nya {command}: the item's text {text:?} holds the message {message:?}");
    }
}

#[test]
fn r402_neovim_0_13_is_the_tools_pin_and_on_path() {
    let platform = Platform::real();
    let budgets: toml::Table =
        toml::from_str(&file_text(&platform, Path::new(BUDGETS_PATH))).expect("budgets.toml parses");
    assert_eq!(budgets["tools"].get("neovim").and_then(toml::Value::as_str), Some(NEOVIM_VERSION));
    let output = process_run(&platform, Path::new("nvim"), &["--version"], Vec::new());
    assert_eq!(output.code, Some(0));
    let version = String::from_utf8(output.stdout).expect("nvim --version prints UTF-8");
    assert_eq!(version.lines().next(), Some(format!("NVIM v{NEOVIM_VERSION}").as_str()));
}

#[test]
fn r402_filetype_nya_for_nl_ni_nc_over_neovims_mapping() {
    let platform = Platform::real();
    let result = neovim_run(&platform, "filetype", FILETYPE_BODY, &[]);
    for extension in NYA_EXTENSIONS {
        assert_eq!(result["matched"][extension], "nya", "vim.filetype.match maps .{extension} to nya");
        assert_eq!(result["edited"][extension], "nya", "a .{extension} buffer has filetype nya");
    }
}

#[test]
fn r402_nya_parser_builds_and_registers_the_repository_grammar() {
    let built = parser_built();
    let platform = Platform::real();
    assert_eq!(built["generate"], 1, "`:Nya parser` runs tree-sitter generate once: {built}");
    assert_eq!(built["build"], 1, "`:Nya parser` runs tree-sitter build once: {built}");
    assert!(platform.files.exists(&checkout(&platform).join(PARSER_PATH)), "{PARSER_PATH} is written");
    let library = checkout(&platform).join(PARSER_PATH).display().to_string();
    let added = built["added"].as_array().expect("the plugin's registrations");
    assert!(
        added.iter().any(|call| call["language"] == "nya" && call["path"] == library.as_str()),
        "the plugin registers {library} as the nya parser with vim.treesitter.language.add: {added:?}"
    );
    assert_eq!(built["root"], "source_file");
    assert_eq!(built["error_node"], false, "{HELLO_PATH} parses without an error node");
    let tracked = process_run(&platform, Path::new("git"), &["ls-files", GRAMMAR_SOURCE_DIRECTORY], Vec::new());
    assert_eq!(tracked.code, Some(0));
    assert!(tracked.stdout.is_empty(), "{GRAMMAR_SOURCE_DIRECTORY} is never committed");
    for generated in ["editors/tree-sitter-nya/src/parser.c", PARSER_PATH] {
        let ignored = process_run(&platform, Path::new("git"), &["check-ignore", "--quiet", generated], Vec::new());
        assert_eq!(ignored.code, Some(0), "git ignores {generated}");
    }
}

#[test]
fn r402_nya_parser_offered_when_the_library_is_missing_or_older_than_the_grammar() {
    parser_built();
    let platform = Platform::real();
    for (case, offered) in [("offer_missing", true), ("offer_stale", true), ("offer_fresh", false)] {
        let plugin = plugin_copy(&platform, case);
        let library = plugin.join("parser/nya.so");
        let grammar = plugin.parent().expect("the copy holds editors/").join("tree-sitter-nya/grammar.js");
        match case {
            "offer_missing" => platform.files.remove_file(&library).expect("the copied library is removed"),
            "offer_stale" => mtime_set_long_ago(&platform, &library),
            _ => mtime_set_long_ago(&platform, &grammar),
        }
        let result = neovim_run_from(&platform, &plugin, case, OFFER_BODY, &[]);
        assert_eq!(result["filetype"], "nya", "case {case}: {result}");
        let offers = strings(&result["offers"]);
        assert_eq!(!offers.is_empty(), offered, "case {case}: `:Nya parser` offered: {offers:?}");
        assert_eq!(result["generate"], 0, "case {case}: an offer builds nothing until taken: {result}");
        assert_eq!(result["build"], 0, "case {case}: an offer builds nothing until taken: {result}");
    }
}

#[test]
fn r402_queries_one_copy_in_the_plugin_and_used_by_core() {
    parser_built();
    let platform = Platform::real();
    let root = checkout(&platform);
    let query_directory = root.join(QUERY_DIRECTORY);
    let names: Vec<String> = platform
        .files
        .read_dir(&query_directory)
        .expect("the query directory lists")
        .iter()
        .map(|path| path.file_name().expect("a query file has a name").to_string_lossy().into_owned())
        .collect();
    let mut names = names;
    names.sort();
    assert_eq!(names, QUERY_FILES, "highlight, injection, fold and text object queries in {QUERY_DIRECTORY}");
    assert!(!platform.files.exists(&root.join(GRAMMAR_QUERY_DIRECTORY)), "{GRAMMAR_QUERY_DIRECTORY} is removed");
    let manifest: serde_json::Value =
        serde_json::from_str(&file_text(&platform, Path::new(GRAMMAR_MANIFEST_PATH))).expect("tree-sitter.json parses");
    assert_eq!(manifest["grammars"][0]["highlights"], HIGHLIGHTS_FROM_GRAMMAR);
    let result = neovim_run(&platform, "queries", QUERIES_BODY, &[]);
    assert_eq!(result["filetype"], "nya");
    assert_eq!(result["foldexpr"], "v:lua.vim.treesitter.foldexpr()");
    assert_eq!(result["highlighted"], true, "core Neovim highlights a nya buffer through the query");
    for name in ["highlights", "injections", "folds", "textobjects"] {
        let expected = query_directory.join(format!("{name}.scm")).display().to_string();
        assert_eq!(strings(&result["files"][name]), [expected], "the one {name} query on the runtime path");
        assert_eq!(result["loaded"][name], true, "the {name} query parses");
    }
    for name in ["indents", "locals"] {
        assert_eq!(strings(&result["files"][name]), Vec::<String>::new(), "no {name} query");
    }
}

/// Deletes text object `object` from inside the first body of `TWO_FUNCTIONS`, in operator-pending mode, `d<object>`,
/// and in visual mode, `v<object>d`, and holds what remains to `expected`.
fn text_object_deletes(object: &str, expected: &str) {
    parser_built();
    let platform = Platform::real();
    let query = checkout(&platform).join(QUERY_DIRECTORY).join("textobjects.scm").display().to_string();
    for (mode, keys) in [("operator_pending", format!("d{object}")), ("visual", format!("v{object}d"))] {
        let case = format!("text_object_{object}_{mode}");
        file_write(&platform, &case_directory(&platform, &case).join("main.nl"), TWO_FUNCTIONS);
        let result = neovim_run(&platform, &case, TEXT_OBJECT_BODY, &[("NYA_TEST_KEYS", keys.clone())]);
        assert_eq!(result["filetype"], "nya");
        assert_eq!(
            strings(&result["files"]),
            std::slice::from_ref(&query),
            "the one text object query on the runtime path"
        );
        let remaining: String = strings(&result["lines"]).iter().map(|line| line.trim()).collect();
        assert_eq!(remaining, expected, "`{keys}` in the first body");
    }
}

#[test]
fn r402_text_object_af_is_a_function_in_visual_and_operator_pending_mode() {
    text_object_deletes("af", SECOND_ONLY);
}

#[test]
fn r402_text_object_if_is_a_body_in_visual_and_operator_pending_mode() {
    text_object_deletes("if", FIRST_EMPTIED);
}

#[test]
fn r402_injections_reach_holes_asm_and_literals_only_where_installed() {
    parser_built();
    let platform = Platform::real();
    let directory = case_directory(&platform, "injections");
    file_write(&platform, &directory.join("before/main.nl"), INJECTED);
    file_write(&platform, &directory.join("after/main.nl"), INJECTED);
    let result = neovim_run(&platform, "injections", INJECTIONS_BODY, &[]);
    for language in INJECTED_LANGUAGES {
        assert!(result["before"].get(language).is_none(), "no {language} injection without its parser: {result}");
    }
    for phase in ["before", "after"] {
        assert!(
            result[phase].get(UNLISTED_LANGUAGE).is_none(),
            "{phase}: a prefix off the static list injects nothing, even with its parser installed: {result}"
        );
    }
    for phase in ["before", "after"] {
        let holes = regions(&result[phase]["nya"]);
        assert!(
            holes.contains(&(6, "after".to_owned())),
            "{phase}: the f-string hole injects nya over its expression: {holes:?}"
        );
    }
    let after = &result["after"];
    assert_eq!(regions(&after["re"]), [(5, "[a-z]+".to_owned())], "the re literal injects re over its text");
    assert_eq!(regions(&after["asm"]), [(7, "rdtsc".to_owned())], "the asm block injects asm over its text");
    for (language, row, start) in [("sql", 3, "select id from todos where id > "), ("html", 4, "<p>")] {
        let found = regions(&after[language]);
        assert!(!found.is_empty(), "the {language} literal injects {language}: {after}");
        assert!(found.iter().all(|(at, _)| *at == row), "every {language} region is in its literal: {found:?}");
        let text: String = found.iter().map(|(_, text)| text.as_str()).collect();
        assert!(text.starts_with(start), "the {language} regions start at the literal's text: {found:?}");
    }
}

#[test]
fn r402_lsp_started_through_vim_lsp_config_with_semantic_tokens() {
    parser_built();
    let platform = Platform::real();
    let result = neovim_run(&platform, "lsp", LSP_BODY, &[]);
    assert_eq!(result["clients"], 1, "one client attaches to a nya buffer");
    let command = strings(&result["command"]);
    assert_eq!(command.len(), 2, "the client runs nya lsp: {command:?}");
    assert_eq!(Path::new(&command[0]).file_name().and_then(|name| name.to_str()), Some("nya"));
    assert_eq!(command[1], "lsp");
    assert_eq!(strings(&result["configured"]), command, "the client's command is the one vim.lsp.config holds");
    assert_eq!(result["semantic_tokens"], true, "semantic tokens are on");
    assert_eq!(result["spawned"].as_array().map(Vec::len), Some(1), "one nya lsp process: {}", result["spawned"]);
}

#[test]
fn r402_inlay_hints_are_on_and_switched_off_by_the_one_setting() {
    parser_built();
    let platform = Platform::real();
    let hints = |setting: &str| neovim_run(&platform, "hints", HINTS_BODY, &[("NYA_TEST_HINTS", setting.to_owned())]);
    assert_eq!(hints("null")["enabled"], true, "on without a setting");
    assert_eq!(hints("false")["enabled"], false);
    let types_alone = hints(r#"{ "arguments": false }"#);
    assert_eq!(types_alone["enabled"], true);
    assert_eq!(types_alone["told"]["nya"]["hints"]["arguments"], false, "the server gives types alone");
}

/// The case the designer reported, with the shipped `bindings/` and `engine/` and the built server.
#[test]
fn completion_offers_the_bindings_and_the_engine_and_imports_them() {
    parser_built();
    let platform = Platform::real();
    let source = "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    WRITTEN\n};\n";
    for (written, name, scope, accepted, import) in [
        ("SDL_In", "SDL_Init", "sdl", "sdl.SDL_Init", "const sdl := scope \"sdl\";"),
        // `std/process` has a `StartOptions` too.
        ("StartOp", "StartOptions", "engine/window", "window.StartOptions", "const window := scope \"engine/window\";"),
    ] {
        let text = source.replace("WRITTEN", written);
        file_write(&platform, &case_directory(&platform, "completion").join("main.nl"), &text);
        let variables = [
            ("NYA_TEST_WRITTEN", written.to_owned()),
            ("NYA_TEST_NAME", name.to_owned()),
            ("NYA_TEST_SCOPE", scope.to_owned()),
        ];
        let result = neovim_run(&platform, "completion", COMPLETION_BODY, &variables);
        let expected = text.replace(written, accepted).replace("const io :=", &format!("{import}\nconst io :="));
        assert_eq!(result["text"], expected.as_str());
    }
}

#[test]
fn r402_format_on_save_is_the_servers_formatting() {
    parser_built();
    let platform = Platform::real();
    let path = case_directory(&platform, "format").join("main.nl");
    file_write(&platform, &path, HELLO_UNFORMATTED);
    let result = neovim_run(&platform, "format", FORMAT_BODY, &[]);
    assert_eq!(strings(&result["spawned"]), Vec::<String>::new(), "a save spawns no process, no second nya run");
    assert_eq!(result["modified"], false);
    assert_eq!(file_text(&platform, &path), HELLO_FORMATTED, "the saved file is formatted");
}

#[test]
fn r402_nya_check_fills_quickfix_from_diagnostic_events() {
    quickfix_equals_events("check");
}

#[test]
fn r402_nya_build_fills_quickfix_from_diagnostic_events() {
    quickfix_equals_events("build");
}

#[test]
fn r402_nya_run_fills_quickfix_from_diagnostic_events() {
    quickfix_equals_events("run");
}

#[test]
fn r402_nya_test_fills_quickfix_from_diagnostic_events() {
    quickfix_equals_events("test");
}

#[test]
fn r402_nya_watch_replaces_quickfix_at_each_watch_event() {
    parser_built();
    let platform = Platform::real();
    let directory = case_directory(&platform, "watch");
    file_write(&platform, &directory.join("main.nl"), WAITING);
    file_write(&platform, &directory.join("broken/main.nl"), WAITING_BROKEN);
    file_write(&platform, &directory.join("edited/main.nl"), WAITING_EDITED);
    let diagnostics = command_diagnostics(&platform, "check", &directory.join("broken/main.nl"));
    assert_eq!(diagnostics.len(), 1, "the broken save has one diagnostic: {diagnostics:?}");
    let span = primary_span(&diagnostics[0]);
    let line = span["line"].as_u64().expect("a span has a line");
    let message = diagnostics[0]["message"].as_str().expect("a diagnostic has a message").to_owned();
    let result = neovim_run(
        &platform,
        "watch",
        WATCH_BODY,
        &[("NYA_TEST_LINE", line.to_string()), ("NYA_TEST_MESSAGE", message)],
    );
    let argv = strings(&result["argv"]);
    assert!(format_json(&argv), "nya watch runs with -format json: {argv:?}");
    let path_text = directory.join("main.nl").display().to_string();
    assert!(argv.contains(&path_text), "nya watch is given the current buffer's path: {argv:?}");
    assert_eq!(result["running"], true, "nya watch runs as a job across saves");
}

#[test]
fn r402_headless_every_example_and_std_file_parses_and_diagnostics_equal_check() {
    parser_built();
    let platform = Platform::real();
    let root = checkout(&platform);
    let listed =
        process_run(&platform, Path::new("git"), &["ls-files", "examples", "lib/std", "lib/language"], Vec::new());
    assert_eq!(listed.code, Some(0));
    let paths: Vec<PathBuf> = String::from_utf8(listed.stdout)
        .expect("git lists UTF-8 paths")
        .lines()
        .filter(|path| {
            Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| NYA_EXTENSIONS.contains(&extension))
        })
        .map(|path| root.join(path))
        .collect();
    assert!(paths.iter().any(|path| path.ends_with(HELLO_PATH)), "the walk reaches {HELLO_PATH}: {paths:?}");
    let mut expected = serde_json::Map::new();
    let mut checked = Vec::new();
    for (path, mut diagnostics) in paths.iter().zip(files_check(&platform, &paths)) {
        let path_text = path.display().to_string();
        diagnostics.retain(|diagnostic| primary_span(diagnostic)["file"] == path_text);
        expected.insert(path.display().to_string(), serde_json::Value::from(diagnostics.len()));
        checked.push((path.display().to_string(), diagnostics));
    }
    let directory = case_directory(&platform, "every_file");
    file_write(&platform, &directory.join("expected.json"), &serde_json::Value::Object(expected).to_string());
    let result = neovim_run(&platform, "every_file", EVERY_FILE_BODY, &[]);
    for (path, diagnostics) in &checked {
        let file = &result[path.as_str()];
        assert_eq!(file["filetype"], "nya", "{path} opens as nya");
        assert_eq!(file["error_node"], false, "{path} parses without an error node");
        let mut received: Vec<_> = file["diagnostics"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        let line = item["line"].as_u64().expect("a line");
                        let column = item["column"].as_u64().expect("a column");
                        diagnostic_key(line, column, &item["code"], item["message"].as_str().expect("a message"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut expected: Vec<_> = diagnostics
            .iter()
            .map(|diagnostic| {
                let span = primary_span(diagnostic);
                let line = span["line"].as_u64().expect("a span has a line");
                let column = span["column"].as_u64().expect("a span has a column");
                let message = diagnostic["message"].as_str().expect("a diagnostic has a message");
                diagnostic_key(line, column, &diagnostic["code"], message)
            })
            .collect();
        received.sort();
        expected.sort();
        assert_eq!(received, expected, "the plugin's diagnostics of {path} equal nya check -format json's");
    }
}
