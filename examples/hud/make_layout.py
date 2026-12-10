#!/usr/bin/env python3
"""Build the HUD demo layout from small Python helpers.

    python3 examples/hud/make_layout.py

The result is `examples/hud/layout.json`; install it with `install.sh`.
"""

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent
MONO = "DejaVu Sans Mono"
CYAN = "#9fe4ff"
# Secondary captions sit over near-dark panels/gradients; the old #7fa8c0 was
# only ~3:1 on #0a1a2a and the starfield speckles broke up the letterforms.
# Keep the cyan/blue family but lift it to a contrast that survives 8.5px text.
DIM = "#a9c8dc"
ACCENT = "#5fd0ff"

LOG = [
    "00:41:09  telemetry link established",
    "00:41:12  orbital body locked",
    "00:41:18  core temperature 8.4K",
    "00:41:26  spectrum sweep complete",
    "00:41:33  terrain mesh loaded",
    "00:41:40  river path resolved",
    "00:41:52  archive index rebuilt",
    "00:42:03  signal lock 98.7%",
    "00:42:11  power output 84%",
    "00:42:19  grid sync nominal",
    "00:42:27  no anomalies detected",
    "00:42:31  awaiting next cycle",
]


def text(value, size=10, color=DIM, weight=None, family=MONO):
    style = {"font_size": size, "color": color, "font_family": family}
    if weight:
        style["weight"] = weight
    return {"type": "text", "text": value, "style": style}


def divider(color="#1d567c"):
    return {"type": "divider", "style": {"height": 1, "border": color}}


def image(src, width, height, fit="cover"):
    return {
        "type": "image",
        "src": f"hud/assets/{src}",
        "style": {"width": width, "height": height, "image_fit": fit},
    }


def panel(
    children,
    width=None,
    height=None,
    flex=None,
    pad=6,
    gap=3,
    border="#1d567c",
    glow="#1d567c",
    alpha=0.35,
    gradient=("#0a1a2a", "#03080f"),
    angle=165,
    animate=None,
    animate_speed=None,
    animate_amount=None,
):
    style = {
        "gradient": list(gradient),
        "gradient_angle": angle,
        "border": border,
        "border_width": 1,
        "radius": 4,
        "padding": pad,
        "gap": gap,
        "glow": glow,
        "glow_blur": 10,
        "glow_alpha": alpha,
    }
    if width is not None:
        style["width"] = width
    if height is not None:
        style["height"] = height
    if flex is not None:
        style["flex"] = flex
    if animate is not None:
        style["animate"] = animate
    if animate_speed is not None:
        style["animate_speed"] = animate_speed
    if animate_amount is not None:
        style["animate_amount"] = animate_amount
    return {"type": "column", "style": style, "children": children}


def row(children, gap=4, flex=None):
    style = {"gap": gap, "align": "center"}
    if flex is not None:
        style["flex"] = flex
    return {"type": "row", "style": style, "children": children}


def lines(items, size=8.5, color=DIM):
    return [text(item, size, color) for item in items]


left = [
    panel(
        [
            text("NEXUS OBSERVATORY", 11, CYAN, "bold"),
            divider(),
            image("orb_blue.png", 176, 86, "contain"),
            text("SECTOR 04 · ORBITAL BODY", 8.5, DIM),
        ]
    ),
    panel(
        [
            row(
                [
                    image("chart_ring.png", 78, 78, "contain"),
                    {
                        "type": "column",
                        "style": {"gap": 1},
                        "children": [
                            text("CORE", 9, DIM),
                            text("8.4K", 22, CYAN, "bold"),
                            text("STABLE", 8.5, "#6fe0b0"),
                        ],
                    },
                ]
            ),
            divider(),
            text("FLUX 0.42 · SPIN 0.18", 8.5, DIM),
        ],
        animate="pulse",
        animate_speed=3.6,
        animate_amount=0.4,
    ),
    panel(
        [
            text("TELEMETRY", 10, CYAN, "bold"),
            image("chart_line.png", 176, 54, "contain"),
            text("LOAD 38% · SYNC 99.2", 8.5, DIM),
        ],
        animate="scan",
        animate_speed=6.0,
    ),
    panel(
        [
            text("SPECTRUM", 10, CYAN, "bold"),
            image("chart_wave.png", 176, 50, "contain"),
            text("BAND 04..09 · QUIET", 8.5, DIM),
        ]
    ),
    panel(
        [
            text("EVENT BUFFER", 10, CYAN, "bold"),
            divider(),
            *lines(
                [
                    "04:11  flare suppressed",
                    "04:16  mesh refined",
                    "04:22  drift corrected",
                    "04:29  buffer flushed",
                ]
            ),
        ],
        flex=1,
    ),
]

right = [
    panel(
        [
            text("SYSTEM LOG", 11, CYAN, "bold"),
            divider(),
            *lines(LOG, 8.25),
        ],
        flex=1,
    ),
    panel(
        [
            text("ORBITAL BODY", 10, CYAN, "bold"),
            row(
                [
                    image("orb_red.png", 66, 66, "contain"),
                    {
                        "type": "column",
                        "style": {"gap": 1},
                        "children": [
                            text("MASS   3.4e9", 8.5, DIM),
                            text("TEMP   8.4K", 8.5, DIM),
                            text("SPIN   0.42", 8.5, DIM),
                        ],
                    },
                ]
            ),
        ],
        animate="scan",
        animate_speed=5.0,
    ),
    panel(
        [
            text("POWER GRID", 10, CYAN, "bold"),
            image("chart_bars.png", 230, 52, "contain"),
            text("OUTPUT 84% · 12 CELLS", 8.5, DIM),
        ]
    ),
    panel(
        [
            text("SIGNAL", 10, CYAN, "bold"),
            row(
                [
                    image("chart_ring.png", 74, 74, "contain"),
                    {
                        "type": "column",
                        "style": {"gap": 1},
                        "children": [
                            text("LOCK", 8.5, DIM),
                            text("98.7%", 18, CYAN, "bold"),
                            text("UPLINK", 8.5, "#6fe0b0"),
                        ],
                    },
                ]
            ),
        ],
        animate="pulse",
        animate_speed=2.8,
        animate_amount=0.5,
    ),
]

bottom = [
    panel(
        [
            text("ACCESS", 10, CYAN, "bold"),
            divider(),
            *lines(["LEVEL 04", "TOKEN OK", "NODE 11", "LATENCY 12ms"]),
        ],
        flex=1,
    ),
    panel(
        [
            text("TERRAIN", 10, CYAN, "bold"),
            image("land.png", 190, 70, "cover"),
            text("SECTOR 11 · RIDGE", 8.5, DIM),
        ],
        flex=1,
    ),
    panel(
        [
            text("FLOW", 10, CYAN, "bold"),
            image("chart_wave.png", 190, 48, "contain"),
            text("Δ 0.018 · RIVER BED", 8.5, DIM),
        ],
        flex=1,
    ),
    panel(
        [
            text("ARCHIVE", 10, CYAN, "bold"),
            row(
                [
                    image("orb_violet.png", 56, 56, "contain"),
                    {
                        "type": "column",
                        "style": {"gap": 1},
                        "children": [
                            text("42 NODES", 8.5, DIM),
                            text("3.2 TB", 8.5, DIM),
                            text("SYNCED", 8.5, "#6fe0b0"),
                        ],
                    },
                ]
            ),
        ],
        flex=1,
    ),
    panel(
        [
            text("GRID", 10, CYAN, "bold"),
            divider(),
            *lines(
                [
                    "CELL A  NOMINAL",
                    "CELL B  NOMINAL",
                    "CELL C  DRIFT",
                    "CELL D  NOMINAL",
                ]
            ),
        ],
        flex=1,
    ),
]

layout = {
    "type": "column",
    "style": {
        "background": "#02040a",
        "image": "hud/assets/bg.png",
        "image_fit": "cover",
        "image_opacity": 0.9,
        "padding": 6,
        "gap": 6,
    },
    "children": [
        {
            "type": "slot",
            "slot": "status",
            "style": {
                "border": "#1d567c",
                "border_width": 1,
                "radius": 4,
                "padding": 2,
                "gradient": ["#071a2b", "#02040a"],
                "gradient_angle": 90,
                "glow": "#1d567c",
                "glow_blur": 10,
                "glow_alpha": 0.35,
                "animate": "pulse",
                "animate_speed": 4.0,
                "animate_amount": 0.3,
            },
        },
        {
            "type": "row",
            "style": {"flex": 1.0, "gap": 6},
            "children": [
                {"type": "column", "style": {"width": 192, "gap": 6, "animate": "slide", "animate_speed": 0.6}, "children": left},
                {
                    "type": "slot",
                    "slot": "workspace",
                    "style": {
                        "flex": 1.0,
                        "border": "#2b6f9c",
                        "border_width": 1,
                        "radius": 4,
                        "glow": "#2b6f9c",
                        "glow_blur": 16,
                        "glow_alpha": 0.3,
                        "animate": "fade",
                        "animate_speed": 0.7,
                    },
                },
                {
                    "type": "column",
                    "style": {
                        "width": 252,
                        "gap": 6,
                        "animate": "slide_right",
                        "animate_speed": 0.6,
                    },
                    "children": right,
                },
            ],
        },
        {
            "type": "row",
            "style": {"height": 146, "gap": 6, "animate": "slide_up", "animate_speed": 0.6},
            "children": bottom,
        },
        {
            "type": "row",
            "style": {
                "height": 40,
                "gap": 6,
                "gradient": ["#071a2b", "#02040a"],
                "gradient_angle": 90,
                "border": "#1d567c",
                "border_width": 1,
                "radius": 4,
                "padding": 2,
                "glow": "#1d567c",
                "glow_blur": 10,
                "glow_alpha": 0.3,
                "animate": "slide_down",
                "animate_speed": 0.6,
            },
            "children": [{"type": "slot", "slot": "toolbar"}],
        },
    ],
}

(ROOT / "layout.json").write_text(
    json.dumps(layout, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
)
print(f"wrote {ROOT / 'layout.json'}")
