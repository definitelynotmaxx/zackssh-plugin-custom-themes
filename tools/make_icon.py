#!/usr/bin/env python3
"""Generate icon.png (128x128) for the Custom Themes plugin.

Requires Pillow. Run from the repository root: python tools/make_icon.py
"""

from pathlib import Path

from PIL import Image, ImageDraw

SIZE = 128
SCALE = 4


def s(value: float) -> int:
    return round(value * SCALE)


def rounded(draw: ImageDraw.ImageDraw, box: tuple[float, float, float, float], radius: float, **kwargs) -> None:
    draw.rounded_rectangle(tuple(s(v) for v in box), radius=s(radius), **kwargs)


def main() -> None:
    image = Image.new("RGBA", (SIZE * SCALE, SIZE * SCALE), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)

    # Terminal-like rounded tile.
    rounded(draw, (4, 4, 124, 124), 24, fill="#0d1013", outline="#2c333b", width=s(1.5))

    # Window controls.
    for x, color in [(19, "#f07178"), (29, "#ffcb6b"), (39, "#4fa377")]:
        rounded(draw, (x - 3, 17 - 3, x + 3, 17 + 3), 3, fill=color)
    draw.line((s(16), s(29), s(112), s(29)), fill="#232a31", width=s(1))

    # Palette swatches.
    swatches = [
        ["#82aaff", "#c792ea", "#4fa377"],
        ["#ffcb6b", "#f07178", "#89ddff"],
    ]
    cell = 26
    gap = 5
    left = (SIZE - (cell * 3 + gap * 2)) / 2
    top = 41
    for row, colors in enumerate(swatches):
        for col, color in enumerate(colors):
            x = left + col * (cell + gap)
            y = top + row * (cell + gap)
            rounded(draw, (x, y, x + cell, y + cell), 6, fill=color)
            # Tiny highlight to give each swatch depth.
            rounded(draw, (x + 3, y + 3, x + cell - 3, y + 10), 3, fill=(255, 255, 255, 30))

    image = image.resize((SIZE, SIZE), Image.Resampling.LANCZOS)
    out = Path(__file__).resolve().parent.parent / "icon.png"
    image.save(out, optimize=True)
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
