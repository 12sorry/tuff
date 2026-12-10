#!/usr/bin/env python3
"""Run a key sequence through a clean Neovim and print the resulting state.

This is the oracle used for differential checks of mdpad's Vim layer.

    python3 tools/vim_oracle.py 'ggx' $'one\ntwo\nthree'

Outputs JSON: text, cursor, mode, visual anchor and the common registers.
`<Esc>`, `<CR>` and friends may be written with Vim's angle-bracket notation.
"""

import json
import os
import subprocess
import sys
import tempfile

LUA = r"""
local text = vim.env.ORACLE_TEXT
local lines = vim.split(text, "\n", { plain = true })
vim.api.nvim_buf_set_lines(0, 0, -1, false, lines)
local keys = vim.api.nvim_replace_termcodes(vim.env.ORACLE_KEYS, true, false, true)
vim.api.nvim_feedkeys(keys, "xt", false)

local cursor = vim.api.nvim_win_get_cursor(0)
local anchor = vim.fn.getpos("v")
local state = {
  text = table.concat(vim.api.nvim_buf_get_lines(0, 0, -1, false), "\n"),
  cursor = { line = cursor[1], col = cursor[2] },
  mode = vim.fn.mode(),
  anchor = { line = anchor[2], col = anchor[3] },
  registers = {
    unnamed = vim.fn.getreg('"'),
    zero = vim.fn.getreg("0"),
    one = vim.fn.getreg("1"),
    small_delete = vim.fn.getreg("-"),
  },
}
vim.fn.writefile({ vim.fn.json_encode(state) }, vim.env.ORACLE_OUT)
"""


def oracle(keys: str, text: str) -> dict:
    with tempfile.TemporaryDirectory() as tmp:
        lua_path = os.path.join(tmp, "oracle.lua")
        out_path = os.path.join(tmp, "out.json")
        with open(lua_path, "w", encoding="utf-8") as handle:
            handle.write(LUA)
        env = dict(os.environ)
        env["ORACLE_TEXT"] = text
        env["ORACLE_KEYS"] = keys
        env["ORACLE_OUT"] = out_path
        subprocess.run(
            [
                "nvim",
                "--headless",
                "-u",
                "NONE",
                "--clean",
                "-c",
                f"luafile {lua_path}",
                "-c",
                "qa!",
            ],
            env=env,
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )
        with open(out_path, encoding="utf-8") as handle:
            return json.load(handle)


if __name__ == "__main__":
    if len(sys.argv) < 3:
        print(__doc__)
        raise SystemExit(2)
    print(json.dumps(oracle(sys.argv[1], sys.argv[2]), ensure_ascii=False, indent=2))
