# HUD demo

A dashboard-style chrome assembled entirely from data: a cosmic background,
two side rails, a bottom instrument row, gradient panels with neon glow and
small chart plates. The centre is the normal mdpad workspace — editor,
vault sidebar and preview.

The preset also ships `theme.toml`: a navy/cyan palette with translucent
editor, sidebar and preview surfaces, plus transparent status/toolbar
backgrounds so the frame's gradient shows through.

Several panels breathe or sweep: the core tile pulses, the telemetry and
orbital panels run a scan line, the signal tile pulses, and the workspace
fades in. They are plain `animate` fields in `layout.json`.

![preview](preview.png)

## Install

```sh
cd examples/hud
./install.sh --activate
```

Or switch it on inside the app: **Настройки → Вид → HUD Observatory**.

`--activate` backs up the current `layout.json` to `layout.json.bak`. Without
it the demo is only copied to `layout.hud.json`, so you can switch later:

```sh
cp ~/.config/mdpad/layout.hud.json ~/.config/mdpad/layout.json
```

The demo is designed for a wide window. Add this to `config.toml`:

```toml
[layout]
window_mode = "maximized"
```

`layout.json` and assets are hot-reloaded, so switching layouts does not need
a restart.

## Live charts

The chart plates in the rails are PNGs. For live ring/area/sparkline charts
inside the workspace, build the example `outline` plugin:

```sh
cd plugins/outline
cargo build --target wasm32-unknown-unknown --release
mkdir -p ~/.config/mdpad/plugins
cp target/wasm32-unknown-unknown/release/outline.wasm ~/.config/mdpad/plugins/
```

Then enable it in `config.toml`:

```toml
[modules]
enabled = [..., "wasm.outline"]

[slots]
sidebar = "wasm.outline"
```

## Regenerate the art

All images are procedural. To rebuild them:

```sh
python3 examples/hud/generate_assets.py
python3 examples/hud/make_layout.py
```

`generate_assets.py` needs Pillow and numpy.
