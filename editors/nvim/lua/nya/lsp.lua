--- `nya lsp` through `vim.lsp.config`, R-402: semantic tokens on, inlay hints on, format on save as the server's
--- `textDocument/formatting`. `vim.g.nya_hints`, read when the server starts, is the one setting for hints: `false`
--- switches them off and `{ types = false }` or `{ arguments = false }` one kind, R-437.
local M = {}

local nya = require('nya')

--- Stops the `nya` configuration, so no buffer starts the server again, and shows why once.
local function server_stop(message)
  vim.lsp.enable('nya', false)
  vim.notify(message, vim.log.levels.ERROR)
end

--- An rpc client as `vim.lsp.rpc.start` makes one over `nya lsp`'s standard streams, but keeping the tail of its
--- standard error, which `vim.lsp.rpc.start` only logs: a server that exits failing stops the configuration and shows
--- that text before Neovim learns of the exit, so the exit is reported once and never restarted.
local function server_start(dispatchers, config)
  local binary, missing = nya.binary_find()
  if not binary then
    vim.schedule(function()
      server_stop(missing)
    end)
    return nil
  end
  local replies, stderr, pending, request_count, exited, terminated = {}, '', '', 0, false, false
  local process

  local function send(message)
    if not process or process:is_closing() then
      return false
    end
    message.jsonrpc = '2.0'
    local body = vim.json.encode(message)
    process:write(('Content-Length: %d\r\n\r\n%s'):format(#body, body))
    return true
  end

  local function problem_report(problem)
    vim.schedule(function()
      vim.notify(('nya lsp: %s'):format(problem), vim.log.levels.ERROR)
    end)
  end

  local function receive(body)
    local ok, message = pcall(vim.json.decode, body)
    if not ok or type(message) ~= 'table' then
      return problem_report(ok and 'the server sent a message that is no object, restart it with :lsp restart' or message)
    end
    if type(message.method) == 'string' and message.id ~= nil then
      vim.schedule(coroutine.wrap(function()
        local handled, result, problem = pcall(dispatchers.server_request, message.method, message.params)
        if not handled then
          result, problem = nil, vim.lsp.rpc.rpc_response_error(vim.lsp.protocol.ErrorCodes.InternalError, result)
        end
        send({
          id = message.id,
          error = problem,
          result = problem == nil and (result == nil and vim.NIL or result) or nil,
        })
      end))
    elseif type(message.method) == 'string' then
      vim.schedule(function()
        dispatchers.notification(message.method, message.params)
      end)
    elseif replies[message.id] then
      local reply = replies[message.id]
      replies[message.id] = nil
      local problem = message.error ~= vim.NIL and message.error or nil
      local result = message.result ~= vim.NIL and message.result or nil
      vim.schedule(function()
        if reply.done then
          reply.done(message.id)
        end
        if not (problem and problem.code == vim.lsp.protocol.ErrorCodes.RequestCancelled) then
          reply.callback(problem, result, message.id)
        end
      end)
    end
  end

  local function read(_, chunk)
    pending = pending .. (chunk or '')
    while true do
      local header_end = pending:find('\r\n\r\n', 1, true)
      if not header_end then
        return
      end
      local length = tonumber(pending:sub(1, header_end):lower():match('content%-length: *(%d+)'))
      if not length then
        pending = ''
        return problem_report('a message without Content-Length')
      end
      local body_end = header_end + 3 + length
      if #pending < body_end then
        return
      end
      receive(pending:sub(header_end + 4, body_end))
      pending = pending:sub(body_end + 1)
    end
  end

  local ok, spawned = pcall(
    vim.system,
    { binary, 'lsp' },
    {
      stdin = true,
      stdout = read,
      stderr = function(_, chunk)
        if chunk then
          stderr = (stderr .. chunk):sub(-4096)
        end
      end,
      cwd = config.cmd_cwd or config.root_dir,
      env = config.cmd_env,
      detach = config.detached,
    },
    vim.schedule_wrap(function(result)
      if (result.code ~= 0 or result.signal ~= 0) and not terminated then
        local text = vim.trim(stderr)
        local ending = result.signal ~= 0 and ('signal %d'):format(result.signal) or ('code %d'):format(result.code)
        server_stop(text ~= '' and text or ('nya lsp exited with %s'):format(ending))
      end
      exited = true
      dispatchers.on_exit(result.code, result.signal)
    end)
  )
  if not ok then
    vim.schedule(function()
      server_stop(spawned)
    end)
    return nil
  end
  process = spawned

  return {
    request = function(method, params, callback, done)
      request_count = request_count + 1
      if not send({ id = request_count, method = method, params = params }) then
        return false
      end
      replies[request_count] = { callback = callback, done = done }
      return true, request_count
    end,
    notify = function(method, params)
      return send({ method = method, params = params })
    end,
    is_closing = function()
      return exited or terminated
    end,
    terminate = function()
      terminated = true
      if not process:is_closing() then
        process:kill(15)
      end
    end,
  }
end

--- Formats `buffer` through the server before each write, when an attached `nya` client formats.
function M.buffer_format_on_save(buffer, group)
  vim.api.nvim_clear_autocmds({ group = group, buffer = buffer, event = 'BufWritePre' })
  vim.api.nvim_create_autocmd('BufWritePre', {
    group = group,
    buffer = buffer,
    callback = function()
      if #vim.lsp.get_clients({ bufnr = buffer, name = 'nya', method = 'textDocument/formatting' }) > 0 then
        vim.lsp.buf.format({ bufnr = buffer, name = 'nya' })
      end
    end,
  })
end

function M.setup()
  vim.lsp.config('nya', {
    cmd = server_start,
    filetypes = { 'nya' },
    root_markers = { 'build.nl', '.git' },
    before_init = function(params, config)
      config.init_options = { nya = { hints = vim.g.nya_hints } }
      params.initializationOptions = config.init_options
    end,
    on_attach = function(client, buffer)
      vim.lsp.semantic_tokens.enable(true, { bufnr = buffer, client_id = client.id })
      vim.lsp.inlay_hint.enable(vim.g.nya_hints ~= false, { bufnr = buffer })
    end,
  })
  vim.lsp.enable('nya')
end

return M
