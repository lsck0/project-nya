-- The plugin's headless test, R-402, run from the repository's root:
--   nvim --headless --clean --cmd "set rtp^=editors/nvim" -l editors/nvim/test/run.lua
-- One line per failure, `FAIL <check> <detail>`, and a nonzero exit when any fails.

local nya = require('nya')
local test_root = vim.fs.joinpath(vim.fn.getcwd(), 'editors', 'nvim', 'test')
local fixtures = vim.fs.joinpath(test_root, 'fixtures')
local scratch = vim.fn.tempname()
vim.fn.mkdir(scratch, 'p')
-- The parser is built from a copy of the grammar into the scratch directory, leaving the checkout's own alone.
local grammar_copy = vim.fs.joinpath(scratch, 'tree-sitter-nya')
assert(vim.system({ 'cp', '-R', nya.grammar_root, grammar_copy }):wait().code == 0, 'the grammar does not copy')
local link = vim.fs.joinpath(scratch, 'link')
assert(vim.uv.fs_symlink(vim.fs.dirname(test_root), link))
local linked = vim
  .system({ vim.v.progpath, '--headless', '--clean', '--cmd', 'set rtp^=' .. link, '+lua io.write(require("nya").grammar_root)', '+qa' }, { text = true })
  :wait()
local linked_root = nya.grammar_root
nya.grammar_root = grammar_copy
nya.parser_path = vim.fs.joinpath(scratch, 'parser', 'nya.so')
-- Neovim loads `parser/nya.so` of any directory on the runtimepath by itself, so the plugin's directory gives way to
-- its entries without the parser a checkout may hold.
local plugin_root = vim.fs.dirname(test_root)
local plugin_view = vim.fs.joinpath(scratch, 'plugin_view')
vim.fn.mkdir(plugin_view, 'p')
for name in vim.fs.dir(plugin_root) do
  if name ~= 'parser' then
    assert(vim.uv.fs_symlink(vim.fs.joinpath(plugin_root, name), vim.fs.joinpath(plugin_view, name)))
  end
end
vim.opt.runtimepath:remove({ 'editors/nvim', plugin_root })
vim.opt.runtimepath:prepend(plugin_view)
vim.o.foldenable = false
vim.o.report = 10000

local failures = {}
local checks = 0
local function check(name, ok, detail)
  checks = checks + 1
  if not ok then
    table.insert(failures, ('FAIL %s %s'):format(name, (detail or ''):gsub('\n', ' ')))
  end
  return ok
end

local function check_equal(name, actual, expected)
  local function show(value)
    return vim.inspect(value, { newline = ' ', indent = '' })
  end
  return check(name, vim.deep_equal(actual, expected), ('got %s, want %s'):format(show(actual), show(expected)))
end

check_equal('root through a symlink', linked.stdout, linked_root)

local messages = {}
vim.notify = function(message)
  table.insert(messages, message)
end

local function wait(name, condition, milliseconds)
  return check(name, vim.wait(milliseconds or 10000, condition, 20), 'timed out')
end

local function write_file(path, text, mode)
  local file = assert(io.open(path, 'w'))
  file:write(text)
  file:close()
  if mode then
    vim.uv.fs_chmod(path, mode)
  end
end

--- The items of the quickfix list `list_id` as comparable rows.
local function list_rows(list_id)
  return vim.tbl_map(function(item)
    return {
      file = item.bufnr > 0 and vim.fn.fnamemodify(vim.api.nvim_buf_get_name(item.bufnr), ':p') or '',
      lnum = item.lnum,
      col = item.col,
      type = item.type,
      text = item.text,
    }
  end, vim.fn.getqflist({ id = list_id, items = 0 }).items)
end

--- Runs a plugin call that ends in `on_done(list_id)` and returns the list's rows.
local function quickfix_rows(name, start)
  local list_id
  start(function(id)
    list_id = id
  end)
  if not wait(name, function()
    return list_id ~= nil
  end) then
    return {}
  end
  return list_rows(list_id)
end

-- The filetype.
for _, extension in ipairs({ 'nl', 'ni', 'nc', 'ns' }) do
  check_equal('filetype .' .. extension, vim.filetype.match({ filename = 'main.' .. extension }), 'nya')
end
local binary_path = vim.fn.tempname() .. '.ns'
local binary_file = assert(io.open(binary_path, 'wb'))
binary_file:write('\x89nys\1\0')
binary_file:close()
check_equal('filetype of a binary .ns', vim.filetype.match({ filename = binary_path }), nil)
os.remove(binary_path)

-- The binary choice.
local real_binary = nya.binary_find()
check('binary checkout', real_binary ~= nil, 'no nya binary: set NYA_BIN or build target/debug/nya')
local saved_path = vim.env.PATH
local path_directory, empty_directory = vim.fs.joinpath(scratch, 'path'), vim.fs.joinpath(scratch, 'empty')
vim.fn.mkdir(path_directory, 'p')
vim.fn.mkdir(empty_directory, 'p')
write_file(vim.fs.joinpath(path_directory, 'nya'), '#!/bin/sh\n', 493)
vim.env.NYA_BIN = '/chosen/nya'
check_equal('binary NYA_BIN', nya.binary_find(), '/chosen/nya')
vim.env.NYA_BIN = nil
vim.env.PATH = path_directory
check_equal('binary PATH', nya.binary_find(), vim.fs.joinpath(path_directory, 'nya'))
vim.env.PATH = empty_directory
local built = vim.fs.joinpath(vim.fn.getcwd(), 'target', 'debug', 'nya')
check_equal('binary target', nya.binary_find(), vim.fn.executable(built) == 1 and built or nil)
vim.env.PATH = saved_path

-- A stand-in `nya`: a language server failing as before P4 or serving test/server.lua, and fixed event streams.
local fake_binary = vim.fs.joinpath(scratch, 'nya')
write_file(fake_binary, table.concat({
  '#!/bin/sh',
  ("printf '%%s\\n' \"$*\" >>'%s'"):format(vim.fs.joinpath(scratch, 'lines')),
  'case "$1" in',
  'lsp) [ -n "$NYA_TEST_LSP_FAIL" ] && { echo "nya lsp: not supported yet: P4" >&2; exit 2; }',
  ("  exec '%s' --headless --clean -l '%s' ;;"):format(vim.v.progpath, vim.fs.joinpath(test_root, 'server.lua')),
  ("check) cat '%s'; exit 1 ;;"):format(vim.fs.joinpath(fixtures, 'check.jsonl')),
  ("build) printf '%%s' \"$(cat '%s')\"; exit 1 ;;"):format(vim.fs.joinpath(fixtures, 'check.jsonl')),
  ("run) cat '%s' ;;"):format(vim.fs.joinpath(fixtures, 'run.jsonl')),
  'watch) [ "$2" = slow ] && exec sleep 60',
  ("  cat '%s'; exit 1 ;;"):format(vim.fs.joinpath(fixtures, 'watch.jsonl')),
  'esac',
  'exit 2',
}, '\n') .. '\n', 493)
vim.env.NYA_BIN = fake_binary

-- A failing server is reported once, by its own message, and never restarted; the missing parser is offered once.
vim.env.NYA_TEST_LSP_FAIL = '1'
local first, second = vim.fs.joinpath(scratch, 'first.nl'), vim.fs.joinpath(scratch, 'second.nl')
write_file(first, 'scope first;\n')
write_file(second, 'scope second;\n')
vim.cmd.edit(first)
local first_buffer = vim.api.nvim_get_current_buf()
wait('lsp failure reported', function()
  return vim.list_contains(messages, 'nya lsp: not supported yet: P4')
end)
vim.cmd.edit(second)
vim.wait(500)
check_equal(
  'lsp failure once',
  vim.tbl_filter(function(message)
    return message:find('lsp') ~= nil
  end, messages),
  { 'nya lsp: not supported yet: P4' }
)
check_equal('lsp no restart', #vim.lsp.get_clients({ name = 'nya' }), 0)
check_equal(
  'parser offered once',
  vim.tbl_filter(function(message)
    return message:find('parser') ~= nil
  end, messages),
  { 'nya parser missing: run :Nya parser' }
)

-- A working server: requests both ways, semantic tokens on, format on save through the server.
vim.env.NYA_TEST_LSP_FAIL = nil
vim.lsp.enable('nya')
vim.cmd.buffer(first_buffer)
local client
wait('lsp attached', function()
  client = vim.lsp.get_clients({ name = 'nya', bufnr = first_buffer })[1]
  return client ~= nil and client.initialized
end)
wait('lsp server request answered', function()
  return vim.iter(vim.diagnostic.get()):any(function(diagnostic)
    return diagnostic.message == 'answered'
  end)
end)
if client then
  check('lsp semantic tokens', vim.lsp.semantic_tokens.is_enabled({ bufnr = first_buffer, client_id = client.id }))
  check('lsp inlay hints', vim.lsp.inlay_hint.is_enabled({ bufnr = first_buffer }))
end
vim.cmd('silent write')
check_equal('format on save', vim.fn.readfile(first), { '// formatted', 'scope first;' })
check('format on save null', pcall(vim.cmd, 'silent write'), 'writing failed')
check_equal('format on save unchanged', vim.fn.readfile(first), { '// formatted', 'scope first;' })

-- The quickfix list from a fixed event stream.
local fixture_file = vim.fn.fnamemodify('a.nl', ':p')
check_equal(
  'quickfix check',
  quickfix_rows('quickfix check', function(on_done)
    nya.command_run('check', {}, on_done)
  end),
  {
    { file = fixture_file, lnum = 1, col = 1, type = 'E', text = '[N0001] missing scope line' },
    { file = '', lnum = 0, col = 0, type = 'W', text = '[N0002] no span' },
  }
)
check_equal(
  'quickfix unterminated last line',
  #quickfix_rows('quickfix unterminated last line', function(on_done)
    nya.command_run('build', {}, on_done)
  end),
  2
)
check_equal('summary unterminated last line', messages[#messages], 'not an event\nnya build: errors 1, warnings 1, exit 1')
local stream = table.concat(vim.fn.readfile(vim.fs.joinpath(fixtures, 'check.jsonl')), '\n') .. '\n'
for _, size in ipairs({ 7, #stream - 9 }) do
  local run = nya.run_new('check')
  for offset = 1, #stream, size do
    nya.run_read(run, stream:sub(offset, offset + size - 1))
  end
  check_equal('events in chunks of ' .. size, #run.items, 2)
  check_equal(
    'summary line in chunks of ' .. size,
    nya.run_summarize(run, { code = 1, stderr = 'nya: note\n' }),
    'nya: note\nnot an event\nnya check: errors 1, warnings 1, exit 1'
  )
end
quickfix_rows('run output', function(on_done)
  nya.command_run('run', {}, on_done)
end)
check_equal('run output', messages[#messages], 'hello\nwarned\nnya run: exit 0')
local replaced_done = false
nya.watch_start({ 'slow' }, function()
  replaced_done = true
end)
check_equal(
  'quickfix watch',
  quickfix_rows('quickfix watch', function(on_done)
    nya.watch_start({}, on_done)
  end),
  {
    { file = fixture_file, lnum = 2, col = 1, type = 'E', text = '[N0001] second' },
    { file = fixture_file, lnum = 3, col = 4, type = 'W', text = '[N0002] third' },
  }
)

check('watch output', vim.list_contains(messages, 'rerun'), 'no output message')
vim.wait(200)
check('watch replaced silently', not replaced_done, 'the replaced watch reported')
check_equal(
  'watch reported once',
  #vim.tbl_filter(function(message)
    return vim.startswith(message, 'nya watch')
  end, messages),
  1
)

-- `:Nya` runs a command on the current buffer's file and takes no argument of its own.
vim.cmd.edit(first)
local lines_path = vim.fs.joinpath(scratch, 'lines')
for _, command in ipairs({ 'build', 'check', 'run', 'test', 'watch' }) do
  vim.fn.delete(lines_path)
  local reported = #messages
  vim.cmd.Nya(command)
  local want = ('%s -format json %s'):format(command, vim.api.nvim_buf_get_name(first_buffer))
  wait('command ran ' .. command, function()
    return #messages > reported
  end)
  check_equal('command line ' .. command, vim.fn.filereadable(lines_path) == 1 and vim.fn.readfile(lines_path), { want })
  vim.fn.delete(lines_path)
  vim.cmd.Nya({ args = { command, 'other.nl' } })
  check_equal('command argument ' .. command, messages[#messages], ('Nya %s takes no argument'):format(command))
end
vim.cmd.enew()
vim.cmd.Nya('check')
check_equal('command without a file', messages[#messages], 'Nya check: the buffer has no file, save it first')
vim.cmd.Nya('chekc')
check_equal('unknown command', vim.startswith(messages[#messages], 'unknown command: Nya chekc, one of '), true)
vim.wait(200)
check_equal('refused commands run nothing', vim.fn.filereadable(lines_path), 0)

-- The parser, built with the pinned CLI, current until grammar.js is newer.
check_equal('parser before the build', vim.treesitter.language.add('nya'), nil)
local build_failure = false
nya.parser_build(function(failure)
  build_failure = failure
end)
if
  wait('parser build', function()
    return build_failure ~= false
  end, 300000) and check('parser build', build_failure == nil, build_failure)
then
  check_equal('parser current', nya.parser_state_find(), 'current')
  local grammar = vim.uv.fs_stat(vim.fs.joinpath(nya.grammar_root, 'grammar.js'))
  vim.uv.fs_utime(nya.parser_path, grammar.mtime.sec - 10, grammar.mtime.sec - 10)
  check_equal('parser stale', nya.parser_state_find(), 'stale')
  vim.uv.fs_utime(nya.parser_path, os.time(), os.time())
end

-- Every file under examples/, lib/std/ and lib/language/: no error node, and the plugin's diagnostics are `nya check
-- -format json`'s.
local function event_rows(events)
  local rows = {}
  for _, line in ipairs(vim.split(events, '\n', { trimempty = true })) do
    local event = vim.json.decode(line, { luanil = { object = true, array = true } })
    if event.event == 'diagnostic' then
      local span = vim.iter(event.spans):find(function(candidate)
        return candidate.primary
      end) or event.spans[1] or {}
      table.insert(rows, {
        file = span.file and vim.fn.fnamemodify(span.file, ':p') or '',
        lnum = span.line or 0,
        col = span.column or 0,
        type = ({ error = 'E', warning = 'W' })[event.severity],
        text = ('[%s] %s'):format(event.code, event.message),
      })
    end
  end
  return rows
end

local corpus = {}
for _, directory in ipairs({ 'examples', 'lib/std', 'lib/language' }) do
  local found = vim.fs.find(function(name)
    return name:match('%.n[lic]$') ~= nil
  end, { path = vim.fs.joinpath(vim.fn.getcwd(), directory), type = 'file', limit = math.huge })
  vim.list_extend(corpus, found)
end
check('corpus', #corpus > 0, 'no file under examples/, lib/std/ or lib/language/')
table.insert(corpus, vim.fs.joinpath(fixtures, 'missing_scope.nl'))
if not real_binary then
  corpus = {}
end

-- Each file is checked once, by the plugin, through a script that also keeps what `nya` was asked and what it printed.
-- The plugin's rows are compared with those read from that output. The runs start in the corpus' order, as many at once
-- as the process has cores, and at most `runs_max`, since each holds some hundred megabytes. Their rows are compared in
-- the corpus' order below.
local runs_max = 16
local kept_directory = vim.fs.joinpath(scratch, 'kept')
vim.fn.mkdir(kept_directory, 'p')
local keeping_binary = vim.fs.joinpath(scratch, 'nya_keeping')
if real_binary then
  write_file(keeping_binary, table.concat({
    '#!/bin/sh',
    ('kept="%s/$(printf \'%%s\' "$4" | tr / _)"'):format(kept_directory),
    'printf \'%s\' "$*" >"$kept.line"',
    ("'%s' \"$@\" >\"$kept.jsonl\""):format(real_binary),
    'code=$?',
    'cat "$kept.jsonl"',
    'exit $code',
  }, '\n') .. '\n', 493)
  vim.env.NYA_BIN = keeping_binary
end
local function kept_read(path, extension)
  local file = io.open(vim.fs.joinpath(kept_directory, (path:gsub('/', '_')) .. extension), 'rb')
  local text = file and file:read('*a') or ''
  if file then
    file:close()
  end
  return text
end
local plugin_rows = {}
local runs_waiting = {}
local function run_next()
  local run = table.remove(runs_waiting, 1)
  if run then
    run()
  end
end
for _, path in ipairs(corpus) do
  table.insert(runs_waiting, function()
    nya.command_run('check', { path }, function(list_id)
      run_next()
      -- Read at once: Neovim keeps the last ten lists alone.
      plugin_rows[path] = list_rows(list_id)
    end)
  end)
end
for _ = 1, math.min(vim.uv.available_parallelism(), runs_max) do
  run_next()
end

for _, name in ipairs({ 'injections', 'folds', 'textobjects' }) do
  local ok, problem = pcall(vim.treesitter.query.get, 'nya', name)
  check('query ' .. name, ok, problem)
end
for _, path in ipairs(corpus) do
  check('open ' .. path, pcall(vim.cmd.edit, path))
  check_equal('filetype ' .. path, vim.bo.filetype, 'nya')
  local parser = vim.treesitter.get_parser(0, 'nya', { error = false })
  if check('parser ' .. path, parser ~= nil, 'no nya parser') then
    local root = parser:parse()[1]:root()
    local error_node = root:has_error()
      and vim.iter(root:iter_children()):find(function(node)
        return node:has_error()
      end)
    check(
      'no error node ' .. path,
      not root:has_error(),
      error_node and ('at line %d'):format(error_node:range() + 1) or 'missing node'
    )
  end
  if wait('diagnostics ' .. path, function()
    return plugin_rows[path] ~= nil
  end, 60000) then
    check_equal('command ' .. path, kept_read(path, '.line'), 'check -format json ' .. path)
    check_equal('diagnostics ' .. path, plugin_rows[path], event_rows(kept_read(path, '.jsonl')))
  end
end

-- Each prefixed literal is its own injected document, its pieces around a hole joined: the Lua parser stands in for
-- SQL, so the broken third literal spoils neither of the first two.
local lua_library = vim.api.nvim_get_runtime_file('parser/lua.so', false)[1]
if check('lua parser', lua_library ~= nil, 'no parser/lua.so on the runtimepath') then
  vim.treesitter.language.add('sql', { path = lua_library, symbol_name = 'lua' })
  vim.cmd.edit(vim.fs.joinpath(fixtures, 'injections.nl'))
  local parser = vim.treesitter.get_parser(0, 'nya', { error = false })
  if check('injection parser', parser ~= nil, 'no nya parser') then
    parser:parse(true)
    local sql = parser:children().sql
    local errors = {}
    for _, tree in pairs(sql and sql:trees() or {}) do
      table.insert(errors, tree:root():has_error())
    end
    table.sort(errors, function(left, right)
      return not left and right
    end)
    check_equal('injection per literal', errors, { false, false, true })
  end
end

-- The text objects over test/fixtures/functions.nl, under both settings of 'selection'.
local function edit_keys(keys, row, column)
  local ok, problem = pcall(function()
    vim.cmd.edit({ args = { vim.fs.joinpath(fixtures, 'functions.nl') }, bang = true })
    vim.api.nvim_win_set_cursor(0, { row, column })
    vim.api.nvim_feedkeys(vim.keycode(keys), 'mx', false)
  end)
  return ok and vim.api.nvim_buf_get_lines(0, 0, -1, false) or problem
end
local function_head = { 'scope functions;', '', 'const main := fn() {', '    let name := "x";' }
local function_apply = { '    apply(fn(x: i32) {', '        return x;', '    });' }
local function_parenthesized = { '    let f := (fn() {', '        x;', '    });' }
local function lines_join(...)
  return vim.iter({ ... }):flatten():totable()
end
for _, selection in ipairs({ 'inclusive', 'exclusive' }) do
  vim.o.selection = selection
  local prefix = 'text object ' .. selection .. ' '
  check_equal(prefix .. 'if', edit_keys('dif', 4, 4), { 'scope functions;', '', 'const main := fn() {', '};' })
  check_equal(prefix .. 'af', edit_keys('daf', 4, 4), { 'scope functions;', '', '' })
  check_equal(
    prefix .. 'ic',
    edit_keys('dic', 6, 8),
    lines_join(function_head, { '    apply(fn(x: i32) {', '    });' }, function_parenthesized, { '};' })
  )
  check_equal(
    prefix .. 'ac',
    edit_keys('dac', 6, 8),
    lines_join(function_head, { '    apply(fn(x: i32) );' }, function_parenthesized, { '};' })
  )
  check_equal(
    prefix .. 'visual af',
    edit_keys('vafd', 6, 8),
    lines_join(function_head, { '    apply();' }, function_parenthesized, { '};' })
  )
  check_equal(
    prefix .. 'parenthesized if',
    edit_keys('dif', 9, 8),
    lines_join(function_head, function_apply, { '    let f := (fn() {', '    });', '};' })
  )
  check_equal(
    prefix .. 'parenthesized af',
    edit_keys('daf', 9, 8),
    lines_join(function_head, function_apply, { '    let f := ();', '};' })
  )
end
vim.o.selection = 'inclusive'

for _, client_running in ipairs(vim.lsp.get_clients()) do
  client_running:stop(true)
end
vim.fn.delete(scratch, 'rf')
for _, failure in ipairs(failures) do
  io.stdout:write(failure, '\n')
end
io.stdout:write(('%s %d checks, %d failed\n'):format(#failures == 0 and 'PASS' or 'FAIL', checks, #failures))
os.exit(#failures == 0 and 0 or 1)
