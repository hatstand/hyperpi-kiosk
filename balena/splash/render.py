# /// script
# requires-python = ">=3.13"
# dependencies = ["pillow==12.0.0"]
# ///
"""Render the kiosk boot splash: balena/splash/splash.png (480x480, dark, round-safe).

balenaOS's Plymouth theme shows this one PNG, scaled to fit the screen, from power-on
until the dashboard takes over the display. Colours come from the design tokens in
balena/slint/ui/tokens.slint. Run with `uv run balena/splash/render.py`.
"""

from pathlib import Path

from PIL import Image, ImageDraw

SIZE = 480
SCALE = 4  # draw at 4x and downsample, for anti-aliased edges
OUT = Path(__file__).with_name("splash.png")

# Design tokens (slint/ui/tokens.slint).
BG = "#05070a"
FG = "#eef2f5"
OK = "#5fd38d"
DOT_OFF = "#3a434d"

# Mark: a 2x2 grid of tiles, one lit, centred a little above the middle.
TILE = 44
GAP = 8
RADIUS = 11
MARK_CENTRE_Y = 226

# Page dots, where the pager draws them (y=440): first page active.
DOTS_Y = 440
DOT = 8
ACTIVE_DOT = 18
DOT_GAP = 6
PAGES = 4

# Colours left after quantising: keeps the PNG small for the fleet config variable.
PALETTE_COLOURS = 64


def box(x: float, y: float, w: float, h: float) -> tuple[int, int, int, int]:
    """Scale a 1x box to the 4x canvas."""
    return (
        round(x * SCALE),
        round(y * SCALE),
        round((x + w) * SCALE),
        round((y + h) * SCALE),
    )


def draw_mark(draw: ImageDraw.ImageDraw) -> None:
    """Draw the 2x2 tile mark, top-left tile lit in --ok."""
    span = 2 * TILE + GAP
    left = (SIZE - span) / 2
    top = MARK_CENTRE_Y - span / 2
    for row in range(2):
        for col in range(2):
            colour = OK if (row, col) == (0, 0) else DOT_OFF
            x = left + col * (TILE + GAP)
            y = top + row * (TILE + GAP)
            draw.rounded_rectangle(box(x, y, TILE, TILE), radius=RADIUS * SCALE, fill=colour)


def draw_dots(draw: ImageDraw.ImageDraw) -> None:
    """Draw the page dots where the pager puts them, first page active."""
    width = ACTIVE_DOT + (PAGES - 1) * DOT + (PAGES - 1) * DOT_GAP
    x = (SIZE - width) / 2
    y = DOTS_Y - DOT / 2
    for page in range(PAGES):
        w = ACTIVE_DOT if page == 0 else DOT
        colour = FG if page == 0 else DOT_OFF
        draw.rounded_rectangle(box(x, y, w, DOT), radius=DOT / 2 * SCALE, fill=colour)
        x += w + DOT_GAP


def main() -> None:
    """Render, quantise and save splash.png."""
    canvas = Image.new("RGB", (SIZE * SCALE, SIZE * SCALE), BG)
    draw = ImageDraw.Draw(canvas)
    draw_mark(draw)
    draw_dots(draw)
    image = canvas.resize((SIZE, SIZE), Image.Resampling.LANCZOS)
    image = image.quantize(PALETTE_COLOURS, dither=Image.Dither.NONE)
    image.save(OUT, optimize=True)
    print(f"{OUT}: {OUT.stat().st_size} bytes")


if __name__ == "__main__":
    main()
