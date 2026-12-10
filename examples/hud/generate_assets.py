#!/usr/bin/env python3
"""Generate the decorative art used by the HUD demo.

Everything is drawn procedurally so the demo stays small and can be
regenerated: a cosmic background, orb thumbnails and small chart plates.

    python3 examples/hud/generate_assets.py
"""

import math
import random
from pathlib import Path

import numpy as np
from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent / "assets"
ROOT.mkdir(parents=True, exist_ok=True)

W, H = 1600, 1000
CX, CY = 800, 360
random.seed(11)
np.random.seed(11)


def background() -> Image.Image:
    y = np.linspace(0.0, 1.0, H)[:, None]
    base = np.zeros((H, W, 3))
    base[..., 0] = 2 + 4 * (1 - y)
    base[..., 1] = 4 + 9 * (1 - y)
    base[..., 2] = 9 + 16 * (1 - y)
    image = Image.fromarray(np.clip(base, 0, 255).astype(np.uint8))

    nebula = Image.new("RGB", (W, H), (0, 0, 0))
    draw = ImageDraw.Draw(nebula)
    for _ in range(70):
        x = random.randint(0, W)
        y0 = random.randint(0, H)
        r = random.randint(60, 280)
        colour = random.choice([(10, 30, 60), (8, 45, 70), (20, 15, 55), (5, 40, 45)])
        draw.ellipse([x - r, y0 - r // 2, x + r, y0 + r // 2], fill=colour)
    nebula = nebula.filter(ImageFilter.GaussianBlur(90))
    image = ImageChops.add(image, nebula)

    draw = ImageDraw.Draw(image)
    for _ in range(1600):
        x = random.randint(0, W - 1)
        yy = random.randint(0, int(H * 0.74))
        b = random.randint(60, 255)
        colour = (b, min(255, b + 10), min(255, b + 28))
        if random.random() < 0.88:
            draw.point((x, yy), fill=colour)
        else:
            draw.ellipse([x - 1, yy - 1, x + 1, yy + 1], fill=colour)

    # Halo behind the sphere.
    glow = Image.new("RGB", (W, H), (0, 0, 0))
    gd = ImageDraw.Draw(glow)
    for r in range(440, 0, -8):
        t = 1.0 - r / 440.0
        a = int(75 * t * t)
        gd.ellipse(
            [CX - r, CY - r, CX + r, CY + r],
            outline=(a // 4, a // 2, a),
        )
    glow = glow.filter(ImageFilter.GaussianBlur(60))
    image = ImageChops.add(image, glow)

    sphere = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    sd = ImageDraw.Draw(sphere)
    radius = 272
    for r in range(radius, 0, -5):
        t = 1.0 - r / radius
        sd.ellipse(
            [CX - r, CY - r, CX + r, CY + r],
            fill=(6 + int(16 * t), 14 + int(40 * t), 34 + int(88 * t), 255),
        )
    for _ in range(8000):
        angle = random.random() * math.tau
        rr = radius * (random.random() ** 0.55)
        x = CX + math.cos(angle) * rr
        y = CY + math.sin(angle) * rr
        b = random.randint(80, 255)
        colour = (int(b * 0.45), int(b * 0.72), 255, random.randint(90, 235))
        size = 1 if random.random() < 0.86 else 2
        sd.ellipse([x - size, y - size, x + size, y + size], fill=colour)
    for r in (radius - 2, radius - 6):
        sd.ellipse(
            [CX - r, CY - r, CX + r, CY + r],
            outline=(120, 200, 255, 90),
            width=1,
        )
    image = Image.alpha_composite(image.convert("RGBA"), sphere).convert("RGB")

    # Core: halo, spikes, hot centre.
    core = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    cd = ImageDraw.Draw(core)
    for r in range(170, 0, -3):
        t = 1.0 - r / 170.0
        cd.ellipse(
            [CX - r, CY - r, CX + r, CY + r],
            fill=(255, int(45 + 95 * t), int(10 + 25 * t), int(150 * t * t)),
        )
    for _ in range(44):
        angle = random.random() * math.tau
        length = random.randint(45, 135)
        x = CX + math.cos(angle) * length
        y = CY + math.sin(angle) * length
        cd.line([CX, CY, x, y], fill=(255, 85, 30, 215), width=random.choice([2, 3, 4]))
    core = core.filter(ImageFilter.GaussianBlur(1.2))
    for r in range(58, 0, -2):
        t = 1.0 - r / 58.0
        cd.ellipse(
            [CX - r, CY - r, CX + r, CY + r],
            fill=(255, int(120 + 110 * t), int(60 + 90 * t), 255),
        )
    cd.ellipse([CX - 14, CY - 14, CX + 14, CY + 14], fill=(255, 245, 225, 255))
    image = Image.alpha_composite(image.convert("RGBA"), core).convert("RGB")

    # Landscape: three ridges, a river of light, bioluminescent specks.
    land = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    ld = ImageDraw.Draw(land)

    def ridge(base_y: int, amplitude: int, colour, seed: int) -> None:
        random.seed(seed)
        points = [(0, H), (0, base_y)]
        x, yy = 0, base_y
        while x < W:
            x += random.randint(18, 60)
            yy = base_y + random.randint(-amplitude, amplitude)
            points.append((x, yy))
        points.append((W, H))
        ld.polygon(points, fill=colour)

    ridge(610, 55, (5, 14, 17, 255), 3)
    ridge(700, 65, (7, 22, 23, 255), 5)
    ridge(790, 48, (8, 30, 26, 255), 8)

    river = [
        (770, 660),
        (830, 720),
        (790, 800),
        (850, 900),
        (830, 1000),
        (760, 1000),
        (740, 900),
        (700, 800),
        (730, 720),
    ]
    ld.polygon(river, fill=(95, 155, 170, 205))

    random.seed(21)
    for _ in range(2600):
        x = random.randint(0, W)
        yy = random.randint(640, H)
        colour = random.choice(
            [(30, 90, 70), (20, 60, 55), (55, 45, 110), (25, 80, 95)]
        )
        ld.point((x, yy), fill=(*colour, random.randint(80, 190)))
    image = Image.alpha_composite(image.convert("RGBA"), land).convert("RGB")
    return image


def glow_chart(draw_fn, size, blur=3):
    plate = Image.new("RGBA", size, (0, 0, 0, 0))
    draw_fn(ImageDraw.Draw(plate))
    glow = plate.filter(ImageFilter.GaussianBlur(blur))
    out = Image.alpha_composite(glow, plate)
    out = Image.alpha_composite(out, plate)
    return out


def chart_bars() -> None:
    w, h = 220, 64
    values = [18, 28, 22, 40, 34, 52, 44, 60, 38, 48]
    colours = [(95, 208, 255), (95, 230, 210), (150, 140, 255)]

    def draw(d):
        step = w / (len(values) + 1)
        for i, value in enumerate(values):
            x = 6 + i * step
            bar = value
            d.rectangle(
                [x, h - 6 - bar, x + 7, h - 6],
                fill=(*colours[i % len(colours)], 230),
            )

    glow_chart(draw, (w, h)).save(ROOT / "chart_bars.png")


def chart_line() -> None:
    w, h = 220, 64
    values = [20, 34, 26, 44, 38, 55, 47, 60, 42, 56, 50, 62]

    def draw(d):
        points = []
        for i, value in enumerate(values):
            points.append((6 + i * (w - 12) / (len(values) - 1), h - 8 - value))
        d.polygon(points + [(w - 6, h - 8), (6, h - 8)], fill=(95, 208, 255, 45))
        d.line(points, fill=(120, 220, 255, 255), width=2, joint="curve")

    glow_chart(draw, (w, h)).save(ROOT / "chart_line.png")


def chart_wave() -> None:
    w, h = 220, 58

    def draw(d):
        for shift, colour in [
            (0, (95, 208, 255, 220)),
            (10, (150, 140, 255, 200)),
            (20, (80, 220, 190, 180)),
        ]:
            points = []
            for x in range(4, w - 4, 2):
                y = h / 2 + math.sin((x + shift) * 0.07) * (14 - shift * 0.3)
                points.append((x, y))
            d.line(points, fill=colour, width=2)

    glow_chart(draw, (w, h), blur=4).save(ROOT / "chart_wave.png")


def chart_ring() -> None:
    size = 118
    plate = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(plate)
    box = [12, 12, size - 12, size - 12]
    d.arc(box, 0, 360, fill=(70, 120, 150, 120), width=6)
    segments = [
        (95, 208, 255, 130),
        (95, 230, 210, 92),
        (255, 190, 90, 54),
        (200, 130, 255, 40),
    ]
    start = -90
    for red, green, blue, sweep in segments:
        d.arc(box, start, start + sweep, fill=(red, green, blue, 235), width=6)
        start += sweep
    glow = plate.filter(ImageFilter.GaussianBlur(4))
    out = Image.alpha_composite(glow, plate)
    out.save(ROOT / "chart_ring.png")


def orbs(image: Image.Image) -> None:
    image.crop((CX - 150, CY - 150, CX + 150, CY + 150)).resize(
        (150, 150), Image.LANCZOS
    ).save(ROOT / "orb_blue.png")

    variants = [
        ("orb_red.png", (255, 120, 70)),
        ("orb_green.png", (90, 240, 190)),
        ("orb_violet.png", (190, 130, 255)),
    ]
    for name, tint in variants:
        tile = Image.new("RGBA", (150, 150), (0, 0, 0, 0))
        d = ImageDraw.Draw(tile)
        for r in range(58, 0, -2):
            t = 1.0 - r / 58.0
            d.ellipse(
                [75 - r, 75 - r, 75 + r, 75 + r],
                fill=(
                    int(tint[0] * 0.3 * t) + 6,
                    int(tint[1] * 0.3 * t) + 8,
                    int(tint[2] * 0.3 * t) + 14,
                    255,
                ),
            )
        for _ in range(1400):
            angle = random.random() * math.tau
            rr = 58 * (random.random() ** 0.5)
            x = 75 + math.cos(angle) * rr
            y = 75 + math.sin(angle) * rr
            b = random.randint(90, 255)
            d.ellipse(
                [x - 1, y - 1, x + 1, y + 1],
                fill=(
                    int(tint[0] * b / 255),
                    int(tint[1] * b / 255),
                    int(tint[2] * b / 255),
                    random.randint(120, 240),
                ),
            )
        tile.save(ROOT / name)

    image.crop((640, 610, 1000, 830)).resize((220, 110), Image.LANCZOS).save(
        ROOT / "land.png"
    )


def main() -> None:
    image = background()
    image.save(ROOT / "bg.png")
    orbs(image)
    chart_bars()
    chart_line()
    chart_wave()
    chart_ring()
    print(f"wrote {ROOT}")


if __name__ == "__main__":
    main()
