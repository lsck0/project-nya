if vim.g.loaded_nya then
  return
end
vim.g.loaded_nya = true
require('nya').setup()
