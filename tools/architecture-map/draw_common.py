"""Shared Pillow drawing helpers for the Phoenix-DRX architecture and roadmap charts.

Run with the bundled Python that has Pillow installed. All coordinates are pixels on a
2200px-wide dark canvas; charts are intentionally rasterized at final resolution so
Chinese labels stay crisp without a browser dependency.
"""
from __future__ import annotations

import math
from functools import lru_cache
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "docs" / "design" / "diagrams"
FONT_REGULAR = r"C:\Windows\Fonts\msyh.ttc"
FONT_BOLD = r"C:\Windows\Fonts\msyhbd.ttc"

BG = "#080d18"
BG_ALT = "#0b1220"
PANEL = "#101a2b"
PANEL_2 = "#0d1626"
LINE = "#223149"
TEXT = "#eff3ff"
MUTED = "#a7b4ce"
DIM = "#70819f"
VIOLET = "#a99bff"
BLUE = "#59aaff"
CYAN = "#56d6ed"
GREEN = "#5be0a0"
AMBER = "#ffc56b"
RED = "#ff8d9d"
PINK = "#f58fbf"


@lru_cache(maxsize=256)
def font(size: int, bold: bool = False) -> ImageFont.FreeTypeFont:
    return ImageFont.truetype(FONT_BOLD if bold else FONT_REGULAR, size=size, index=0)


def new_canvas(width: int, height: int) -> tuple[Image.Image, ImageDraw.ImageDraw]:
    img = Image.new("RGB", (width, height), BG)
    d = ImageDraw.Draw(img)
    # A very quiet dot grid gives the dark canvas depth without competing with data.
    for y in range(24, height, 28):
        for x in range(24, width, 28):
            d.point((x, y), fill="#111c2f")
    # Soft header wash: flat translucent bands, no external image dependencies.
    d.rectangle((0, 0, width, 9), fill=VIOLET)
    return img, d


def rr(d: ImageDraw.ImageDraw, box, radius: int, fill: str, outline: str | None = None, width: int = 2):
    d.rounded_rectangle(tuple(int(v) for v in box), radius=radius, fill=fill, outline=outline, width=width)


def txt(d: ImageDraw.ImageDraw, xy, s: str, size: int, fill: str = TEXT, bold: bool = False, anchor: str = "la"):
    d.text((int(xy[0]), int(xy[1])), s, font=font(size, bold), fill=fill, anchor=anchor)


def pill(d: ImageDraw.ImageDraw, x: int, y: int, label: str, color: str, size: int = 20, pad_x: int = 14, pad_y: int = 8,
         fill: str | None = None, outline: str | None = None, bold: bool = False, center: bool = False) -> int:
    f = font(size, bold)
    tw = int(math.ceil(d.textlength(label, font=f)))
    w, h = tw + 2 * pad_x, size + 2 * pad_y + 2
    if center and center is not False:
        x -= w // 2
    rr(d, (x, y, x + w, y + h), h // 2, fill or PANEL, outline or LINE, 2)
    txt(d, (x + w // 2, y + h // 2 - 1), label, size, color, bold, "mm")
    return w


def wrap_lines(d: ImageDraw.ImageDraw, text: str, f: ImageFont.FreeTypeFont, max_width: int) -> list[str]:
    """Wrap Chinese/English mixed text without losing spaces inside a token."""
    lines: list[str] = []
    for paragraph in text.split("\n"):
        current = ""
        for ch in paragraph:
            if d.textlength(current + ch, font=f) > max_width and current:
                lines.append(current.rstrip())
                current = ch.lstrip() if ch == " " else ch
            else:
                current += ch
        lines.append(current.rstrip())
    return lines


def arrow_right(d: ImageDraw.ImageDraw, x1: int, x2: int, y: int, color: str = DIM, width: int = 3, head: int = 10):
    d.line((x1, y, x2 - head + 2, y), fill=color, width=width)
    d.polygon([(x2, y), (x2 - head, y - head // 2 - 1), (x2 - head, y + head // 2 + 1)], fill=color)


def arrow_down(d: ImageDraw.ImageDraw, x: int, y1: int, y2: int, color: str = DIM, width: int = 3, head: int = 11):
    d.line((x, y1, x, y2 - head + 2), fill=color, width=width)
    d.polygon([(x, y2), (x - head // 2 - 1, y2 - head), (x + head // 2 + 1, y2 - head)], fill=color)


def arrow_diag(d: ImageDraw.ImageDraw, p1: tuple[int, int], p2: tuple[int, int], color: str, width: int = 3, head: int = 10):
    (x1, y1), (x2, y2) = p1, p2
    ang = math.atan2(y2 - y1, x2 - x1)
    bx, by = x2 - head * math.cos(ang), y2 - head * math.sin(ang)
    d.line((x1, y1, bx, by), fill=color, width=width)
    left = ang + math.pi * 0.78
    right = ang - math.pi * 0.78
    d.polygon([(x2, y2), (x2 + head * math.cos(left), y2 + head * math.sin(left)),
               (x2 + head * math.cos(right), y2 + head * math.sin(right))], fill=color)


def header(img: Image.Image, d: ImageDraw.ImageDraw, kicker: str, title: str, subtitle: str, right_tag: str):
    w = img.width
    pill(d, 72, 54, kicker, VIOLET, size=20, fill="#17172d", outline="#3e376d", bold=True)
    txt(d, (72, 104), title, 66, TEXT, True)
    txt(d, (74, 190), subtitle, 26, MUTED)
    # right-aligned meta badge
    f = font(21, True)
    tw = int(d.textlength(right_tag, font=f))
    pill(d, w - 72 - tw - 28, 82, right_tag, VIOLET, size=21, fill="#131b2e", outline="#303e5d", bold=True)
