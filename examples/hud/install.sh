#!/bin/sh
# Install the HUD demo into the mdpad config directory.
#
#   ./install.sh             # keep the current layout, add layout.hud.json
#   ./install.sh --activate  # also make it the active layout (backs up the old one)
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
dest="${XDG_CONFIG_HOME:-$HOME/.config}/mdpad"

mkdir -p "$dest/hud"
cp -R "$here/assets" "$dest/hud/"
cp "$here/layout.json" "$dest/layout.hud.json"
cp "$here/theme.toml" "$dest/theme.hud.toml"

if [ "${1:-}" = "--activate" ]; then
    if [ -f "$dest/layout.json" ]; then
        cp "$dest/layout.json" "$dest/layout.json.bak"
        echo "backup: $dest/layout.json.bak"
    fi
    cp "$here/layout.json" "$dest/layout.json"
    echo "active layout: $dest/layout.json"
else
    echo "installed: $dest/layout.hud.json"
    echo "activate with: cp \"$dest/layout.hud.json\" \"$dest/layout.json\""
fi

echo
echo "For the intended look add to config.toml:"
echo "  [layout]"
echo "  window_mode = \"maximized\""
echo
echo "Live charts in the centre need the outline plugin:"
echo "  cd plugins/outline && cargo build --target wasm32-unknown-unknown --release"
echo "  cp target/wasm32-unknown-unknown/release/outline.wasm \"$dest/plugins/\""
echo "  # then in config.toml: [modules] enabled = [..., \"wasm.outline\"]"
echo "  # and: [slots] sidebar = \"wasm.outline\""
