-- A language server for the plugin's test: it formats by prepending a line, answering null once the line is there,
-- round-trips one request of its own and reports the answer as a diagnostic.
local function message_read()
  local length
  while true do
    local line = io.stdin:read('L')
    if not line then
      os.exit(1)
    end
    if line == '\r\n' then
      break
    end
    length = tonumber(line:match('^Content%-Length: (%d+)')) or length
  end
  return vim.json.decode(io.stdin:read(length))
end

local function message_write(message)
  message.jsonrpc = '2.0'
  local body = vim.json.encode(message)
  io.stdout:write(('Content-Length: %d\r\n\r\n%s'):format(#body, body))
  io.stdout:flush()
end

local uri, text
while true do
  local message = message_read()
  if message.method == 'initialize' then
    message_write({
      id = message.id,
      result = {
        capabilities = {
          textDocumentSync = 1,
          documentFormattingProvider = true,
          semanticTokensProvider = { legend = { tokenTypes = { 'operator' }, tokenModifiers = {} }, full = true },
        },
      },
    })
  elseif message.method == 'textDocument/didOpen' then
    uri, text = message.params.textDocument.uri, message.params.textDocument.text
    message_write({ id = 'probe', method = 'client/registerCapability', params = { registrations = {} } })
  elseif message.id == 'probe' then
    local diagnostic = { range = { start = { line = 0, character = 0 }, ['end'] = { line = 0, character = 1 } } }
    diagnostic.message = 'answered'
    message_write({ method = 'textDocument/publishDiagnostics', params = { uri = uri, diagnostics = { diagnostic } } })
  elseif message.method == 'textDocument/didChange' then
    text = message.params.contentChanges[#message.params.contentChanges].text
  elseif message.method == 'textDocument/formatting' and vim.startswith(text, '// formatted\n') then
    message_write({ id = message.id, result = vim.NIL })
  elseif message.method == 'textDocument/formatting' then
    local start = { line = 0, character = 0 }
    message_write({
      id = message.id,
      result = { { range = { start = start, ['end'] = start }, newText = '// formatted\n' } },
    })
  elseif message.method == 'textDocument/semanticTokens/full' then
    message_write({ id = message.id, result = { data = {} } })
  elseif message.method == 'shutdown' then
    message_write({ id = message.id, result = vim.NIL })
  elseif message.method == 'exit' then
    os.exit(0)
  elseif message.id then
    message_write({ id = message.id, result = vim.NIL })
  end
end
