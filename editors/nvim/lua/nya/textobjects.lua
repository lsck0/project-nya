--- Text objects over `queries/nya/textobjects.scm`, R-402: each match captures an outer node and its inner range, and
--- the innermost match whose outer holds the cursor selects.
local M = {}

local mappings = {
  { lhs = 'af', capture = 'function.outer', description = 'a function' },
  { lhs = 'if', capture = 'function.inner', description = 'inner function' },
  { lhs = 'ac', capture = 'block.outer', description = 'a block' },
  { lhs = 'ic', capture = 'block.inner', description = 'inner block' },
}

local function position_before(row, column, other_row, other_column)
  return row < other_row or (row == other_row and column <= other_column)
end

--- The range, rows and columns from 0, end exclusive, of `capture` in the match with the smallest `.inner` whose
--- `.outer` holds the cursor; of matches sharing that `.inner`, the larger `.outer`, so a declared function selects
--- its declaration.
function M.range_find(buffer, capture)
  local parser = vim.treesitter.get_parser(buffer, 'nya', { error = false })
  if not parser then
    return nil
  end
  local query = vim.treesitter.query.get('nya', 'textobjects')
  local kind = capture:gsub('%.%a+$', '')
  local cursor = vim.api.nvim_win_get_cursor(0)
  local row, column = cursor[1] - 1, cursor[2]
  local best, best_inner_size, best_outer_size
  local root = parser:parse()[1]:root()
  for _, match, metadata in query:iter_matches(root, buffer, row, row + 1) do
    local ranges = {}
    for id, nodes in pairs(match) do
      ranges[query.captures[id]] = vim.treesitter.get_range(nodes[1], buffer, metadata[id])
    end
    local outer, inner = ranges[kind .. '.outer'], ranges[kind .. '.inner']
    if
      outer
      and inner
      and position_before(outer[1], outer[2], row, column)
      and not position_before(outer[4], outer[5], row, column)
    then
      local inner_size, outer_size = inner[6] - inner[3], outer[6] - outer[3]
      if
        not best
        or inner_size < best_inner_size
        or (inner_size == best_inner_size and outer_size > best_outer_size)
      then
        best, best_inner_size, best_outer_size = ranges[capture], inner_size, outer_size
      end
    end
  end
  return best
end

--- Selects `range` visually: linewise when it runs from a line's end to a line's first text, as the inside of a
--- block whose braces stand on their own lines, else charwise.
local function range_select(buffer, range)
  local start_row, start_column, end_row, end_column = range[1], range[2], range[4], range[5]
  local start_line = vim.api.nvim_buf_get_lines(buffer, start_row, start_row + 1, true)[1]
  local end_line = vim.api.nvim_buf_get_lines(buffer, end_row, end_row + 1, true)[1]
  local mode = 'v'
  if start_column >= #start_line and end_line:sub(1, end_column):match('^%s*$') then
    mode, start_row, start_column, end_row, end_column = 'V', start_row + 1, 0, end_row - 1, 0
  elseif end_column == 0 then
    end_row = end_row - 1
    end_column = #vim.api.nvim_buf_get_lines(buffer, end_row, end_row + 1, true)[1]
  end
  if not position_before(start_row, start_column, end_row, end_column - (mode == 'v' and 1 or 0)) then
    return
  end
  vim.api.nvim_win_set_cursor(0, { start_row + 1, start_column })
  vim.cmd.normal({ args = { mode }, bang = true })
  local last_column = vim.o.selection == 'exclusive' and end_column or math.max(end_column - 1, 0)
  vim.api.nvim_win_set_cursor(0, { end_row + 1, last_column })
end

--- Selects `capture` around the cursor in the current buffer.
function M.capture_select(capture)
  local range = M.range_find(0, capture)
  if range then
    range_select(0, range)
  end
end

--- Maps the text objects in `buffer`, through an Ex command so that an operator applies to the selection it makes.
function M.buffer_map(buffer)
  for _, mapping in ipairs(mappings) do
    local command = (":<C-u>lua require('nya.textobjects').capture_select('%s')<CR>"):format(mapping.capture)
    vim.keymap.set({ 'x', 'o' }, mapping.lhs, command, { buffer = buffer, silent = true, desc = mapping.description })
  end
end

return M
