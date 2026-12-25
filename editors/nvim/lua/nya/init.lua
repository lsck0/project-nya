--- nya's language support, R-402: the filetype, the parser from the repository's grammar, the `:Nya` commands over
--- the CLI with the quickfix list, and the buffer settings that wire in folds, text objects and the language server.
local M = {}

-- Resolved, since a package directory may hold a symlink to this plugin.
local source = assert(vim.uv.fs_realpath(debug.getinfo(1, 'S').source:sub(2)))
local plugin_root = vim.fs.dirname(vim.fs.dirname(vim.fs.dirname(source)))
local repository_root = vim.fs.dirname(vim.fs.dirname(plugin_root))

M.grammar_root = vim.fs.joinpath(repository_root, 'editors', 'tree-sitter-nya')
M.parser_path = vim.fs.joinpath(plugin_root, 'parser', 'nya.so')

local levels = vim.log.levels
local commands = { 'build', 'check', 'parser', 'run', 'test', 'watch' }
local severity_types = { error = 'E', warning = 'W' }
local group = vim.api.nvim_create_augroup('nya', {})
local parser_offered, parser_loaded = false, false
local watch_process

--- The `nya` binary: `NYA_BIN` when set, else `nya` on `PATH`, else this checkout's `target/debug/nya`.
function M.binary_find()
  if vim.env.NYA_BIN and vim.env.NYA_BIN ~= '' then
    return vim.env.NYA_BIN
  end
  local on_path = vim.fn.exepath('nya')
  if on_path ~= '' then
    return on_path
  end
  local built = vim.fs.joinpath(repository_root, 'target', 'debug', 'nya')
  if vim.fn.executable(built) == 1 then
    return built
  end
  return nil, 'nya not found: set NYA_BIN, put nya on PATH or build target/debug/nya'
end

--- The quickfix item of one `diagnostic` event of R-336, placed at its primary span.
function M.diagnostic_to_item(event)
  local spans = event.spans or {}
  local span = vim.iter(spans):find(function(candidate)
    return candidate.primary
  end) or spans[1] or {}
  return {
    filename = span.file,
    lnum = span.line,
    col = span.column,
    end_lnum = span.end_line,
    end_col = span.end_column,
    type = severity_types[event.severity],
    text = ('[%s] %s'):format(event.code, event.message),
  }
end

--- A run's state as its events arrive: the diagnostics and the program's output since the last `watch` event, the
--- summary, the lines that were not events.
function M.run_new(command, on_watch)
  return { command = command, items = {}, output = {}, unreadable = {}, pending = '', on_watch = on_watch }
end

--- Feeds a chunk of `-format json` output to `run`, one event per complete line.
function M.run_read(run, chunk)
  local text, consumed = run.pending .. chunk, 1
  for line, rest in text:gmatch('([^\n]*)\n()') do
    consumed = rest
    local ok, event = pcall(vim.json.decode, line, { luanil = { object = true, array = true } })
    if not ok or type(event) ~= 'table' then
      table.insert(run.unreadable, line)
    elseif event.event == 'diagnostic' then
      table.insert(run.items, M.diagnostic_to_item(event))
    elseif event.event == 'output' then
      table.insert(run.output, event.text)
    elseif event.event == 'summary' then
      run.summary = event
    elseif event.event == 'watch' and run.on_watch then
      run.on_watch(run.items, M.output_join(run.output))
      run.items, run.output = {}, {}
    end
  end
  run.pending = text:sub(consumed)
end

--- The text of `output` events as the program printed it, both streams in order, without the final newline.
function M.output_join(texts)
  return (table.concat(texts):gsub('\n$', ''))
end

--- The message that ends a run: the program's output, the standard error, then the summary's nonzero counts and exit
--- code.
function M.run_summarize(run, result)
  local parts = {}
  for name, count in vim.spairs(run.summary and run.summary.counts or {}) do
    if count ~= 0 then
      table.insert(parts, ('%s %d'):format(name, count))
    end
  end
  table.insert(parts, ('exit %d'):format(run.summary and run.summary.exit_code or result.code))
  local printed = M.output_join(run.output)
  local lines = printed == '' and {} or { printed }
  vim.list_extend(lines, vim.split(vim.trim(result.stderr or ''), '\n', { trimempty = true }))
  vim.list_extend(lines, run.unreadable)
  table.insert(lines, ('nya %s: %s'):format(run.command, table.concat(parts, ', ')))
  return table.concat(lines, '\n')
end

--- Replaces the quickfix list `list_id`, or makes a new one, and opens it when it holds an item, the cursor staying
--- where it was; returns the list's id.
local function quickfix_fill(list_id, title, items)
  if not list_id or vim.fn.setqflist({}, 'r', { id = list_id, title = title, items = items }) == -1 then
    vim.fn.setqflist({}, ' ', { title = title, items = items })
    list_id = vim.fn.getqflist({ id = 0 }).id
  end
  if #items > 0 then
    local window = vim.api.nvim_get_current_win()
    vim.cmd.copen()
    vim.api.nvim_set_current_win(window)
  end
  return list_id
end

--- Starts `nya <command> -format json <arguments>`; `on_exit` gets the run, its last line read even without a newline,
--- and the process result on the main loop.
local function run_start(run, arguments, on_exit)
  local binary, missing = M.binary_find()
  if not binary then
    vim.notify(missing, levels.ERROR)
    return
  end
  local line = vim.list_extend({ binary, run.command, '-format', 'json' }, arguments)
  local ok, process = pcall(
    vim.system,
    line,
    {
      text = true,
      stdout = function(_, chunk)
        if chunk then
          M.run_read(run, chunk)
        end
      end,
    },
    vim.schedule_wrap(function(result)
      if run.pending ~= '' then
        M.run_read(run, '\n')
      end
      on_exit(run, result)
    end)
  )
  if not ok then
    vim.notify(process, levels.ERROR)
    return
  end
  return process
end

local function run_report(run, result)
  local level = result.code == 0 and levels.INFO or result.code == 1 and levels.WARN or levels.ERROR
  vim.notify(M.run_summarize(run, result), level)
end

--- Runs `nya <command>` once and fills a new quickfix list from its diagnostics; `on_done` gets the list's id.
function M.command_run(command, arguments, on_done)
  run_start(M.run_new(command), arguments, function(run, result)
    local list_id = quickfix_fill(nil, 'nya ' .. command, run.items)
    run_report(run, result)
    if on_done then
      on_done(list_id)
    end
  end)
end

--- Runs `nya watch` as a job, replacing a running one, which ends silently, and replaces its quickfix list at each
--- `watch` event.
function M.watch_start(arguments, on_done)
  if watch_process then
    watch_process:kill(15)
  end
  local list_id = quickfix_fill(nil, 'nya watch', {})
  local process
  local run = M.run_new(
    'watch',
    vim.schedule_wrap(function(items, printed)
      if watch_process == process then
        list_id = quickfix_fill(list_id, 'nya watch', items)
        if printed ~= '' then
          vim.notify(printed, levels.INFO)
        end
      end
    end)
  )
  process = run_start(run, arguments, function(_, result)
    if watch_process ~= process then
      return
    end
    watch_process = nil
    if #run.items > 0 then
      list_id = quickfix_fill(list_id, 'nya watch', run.items)
    end
    run_report(run, result)
    if on_done then
      on_done(list_id)
    end
  end)
  watch_process = process
end

--- `missing` without a built parser, `stale` when it is older than `grammar.js`, else `current`.
function M.parser_state_find()
  local library = vim.uv.fs_stat(M.parser_path)
  if not library then
    return 'missing'
  end
  local grammar = vim.uv.fs_stat(vim.fs.joinpath(M.grammar_root, 'grammar.js'))
  local built, written = library.mtime, grammar and grammar.mtime or library.mtime
  if written.sec > built.sec or (written.sec == built.sec and written.nsec > built.nsec) then
    return 'stale'
  end
  return 'current'
end

--- Registers the built parser as `nya` and starts it in each of `buffers`.
local function parser_start(buffers)
  local ok, problem = vim.treesitter.language.add('nya', { path = M.parser_path })
  if not ok then
    vim.notify(problem, levels.ERROR)
    return
  end
  parser_loaded = true
  for _, buffer in ipairs(buffers) do
    local started, failure = pcall(vim.treesitter.start, buffer, 'nya')
    if not started then
      vim.notify(failure, levels.ERROR)
    end
  end
end

--- The `tree-sitter` CLI version `benches/budgets.toml` pins under `[tools]`, or nil and why.
local function tree_sitter_pin_read()
  local budgets = vim.fs.joinpath(repository_root, 'benches', 'budgets.toml')
  local file, problem = io.open(budgets)
  if not file then
    return nil, problem
  end
  local section, version = ''
  for line in file:lines() do
    line = vim.trim(line)
    if vim.startswith(line, '[') then
      section = line
    elseif section == '[tools]' then
      version = version or line:match('^tree_sitter%s*=%s*"([^"]+)"')
    end
  end
  file:close()
  if not version then
    return nil, 'benches/budgets.toml pins no tree_sitter under [tools]'
  end
  return version
end

--- Runs each step in `M.grammar_root` in turn while each succeeds; `on_done` gets the failing step's message or nil.
local function steps_run(steps, on_done)
  local step = table.remove(steps, 1)
  if not step then
    return on_done(nil)
  end
  local ok, problem = pcall(
    vim.system,
    step.line,
    { cwd = M.grammar_root, text = true },
    vim.schedule_wrap(function(result)
      local failure = result.code ~= 0 and vim.trim(result.stderr .. result.stdout)
        or step.check and step.check(result.stdout)
      if failure then
        return on_done(('%s: %s'):format(table.concat(step.line, ' '), failure))
      end
      steps_run(steps, on_done)
    end)
  )
  if not ok then
    on_done(problem)
  end
end

--- `:Nya parser`: generates and builds the grammar with the pinned `tree-sitter` into `parser/nya.so`, then
--- registers it; `on_done` gets the failure, or nil.
function M.parser_build(on_done)
  local pinned, unpinned = tree_sitter_pin_read()
  if not pinned then
    vim.notify(unpinned, levels.ERROR)
    if on_done then
      on_done(unpinned)
    end
    return
  end
  local loaded = parser_loaded
  vim.fn.mkdir(vim.fs.dirname(M.parser_path), 'p')
  steps_run({
    {
      line = { 'tree-sitter', '--version' },
      check = function(printed)
        local found = vim.split(vim.trim(printed), '%s+')[2]
        if found ~= pinned then
          return ('tree-sitter %s found, benches/budgets.toml pins %s'):format(found or 'of no version', pinned)
        end
      end,
    },
    { line = { 'tree-sitter', 'generate' } },
    { line = { 'tree-sitter', 'build', '-o', M.parser_path } },
  }, function(failure)
    if failure then
      vim.notify(failure, levels.ERROR)
    elseif loaded then
      vim.notify('nya parser built: restart Neovim to load it', levels.INFO)
    else
      parser_start(vim.tbl_filter(function(buffer)
        return vim.api.nvim_buf_is_loaded(buffer) and vim.bo[buffer].filetype == 'nya'
      end, vim.api.nvim_list_bufs()))
      vim.notify('nya parser built', levels.INFO)
    end
    if on_done then
      on_done(failure)
    end
  end)
end

--- Settings for a `nya` buffer: comments, the parser or the offer to build it, folds, text objects, format on save.
local function buffer_setup(buffer)
  vim.bo[buffer].commentstring = '// %s'
  local state = M.parser_state_find()
  if state ~= 'current' and not parser_offered then
    parser_offered = true
    local reason = state == 'missing' and 'missing' or 'older than grammar.js'
    vim.notify(('nya parser %s: run :Nya parser'):format(reason), levels.WARN)
  end
  if state ~= 'missing' then
    parser_start({ buffer })
  end
  vim.opt_local.foldmethod = 'expr'
  vim.opt_local.foldexpr = 'v:lua.vim.treesitter.foldexpr()'
  require('nya.textobjects').buffer_map(buffer)
  require('nya.lsp').buffer_format_on_save(buffer, group)
end

local function command_complete(lead, line)
  if #vim.split(line, '%s+', { trimempty = false }) > 2 then
    return {}
  end
  return vim.tbl_filter(function(command)
    return vim.startswith(command, lead)
  end, commands)
end

--- `:Nya <command>`: a CLI command runs on the current buffer's file, and none takes an argument, R-402.
local function command_dispatch(options)
  local command = options.fargs[1]
  local path = vim.api.nvim_buf_get_name(0)
  if not vim.list_contains(commands, command) then
    vim.notify(('unknown command: Nya %s, one of %s'):format(command, table.concat(commands, ', ')), levels.ERROR)
  elseif #options.fargs > 1 then
    vim.notify(('Nya %s takes no argument'):format(command), levels.ERROR)
  elseif command == 'parser' then
    M.parser_build()
  elseif path == '' then
    vim.notify(('Nya %s: the buffer has no file, save it first'):format(command), levels.ERROR)
  elseif command == 'watch' then
    M.watch_start({ path })
  else
    M.command_run(command, { path })
  end
end

function M.setup()
  vim.filetype.add({
    extension = {
      nl = 'nya',
      ni = 'nya',
      nc = 'nya',
      -- The binary form opens with 0x89, R-409, and is no text to highlight. The file is asked and not the buffer,
      -- whose bytes nvim has converted by now.
      ns = function(path)
        local file = io.open(path, 'rb')
        local first = file and file:read(1)
        if file then
          file:close()
        end
        return first ~= '\x89' and 'nya' or nil
      end,
    },
  })
  vim.api.nvim_create_autocmd('FileType', {
    group = group,
    pattern = 'nya',
    callback = function(event)
      buffer_setup(event.buf)
    end,
  })
  vim.api.nvim_create_user_command(
    'Nya',
    command_dispatch,
    { nargs = '+', complete = command_complete, desc = 'nya toolchain' }
  )
  vim.api.nvim_create_autocmd('VimLeavePre', {
    group = group,
    callback = function()
      if watch_process then
        watch_process:kill(15)
      end
    end,
  })
  require('nya.lsp').setup()
end

return M
