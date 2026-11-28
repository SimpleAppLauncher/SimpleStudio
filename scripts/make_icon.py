#!/usr/bin/env python3
"""Generate the SimpleStudio app icon set from a single 1024px master."""

from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "icons"
ICONSET = ICONS / "icon.iconset"

SIZE = 1024


def rounded_mask(size: int, radius: int) -> Image.Image:
    mask = Image.new("L", (size, size), 0)
    draw = ImageDraw.Draw(mask)
    draw.rounded_rectangle((0, 0, size - 1, size - 1), radius=radius, fill=255)
    return mask


def gradient(size: int, top: tuple[int, int, int], bottom: tuple[int, int, int]) -> Image.Image:
    image = Image.new("RGB", (size, size))
    draw = ImageDraw.Draw(image)
    for y in range(size):
        t = y / (size - 1)
        color = tuple(round(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        draw.line((0, y, size, y), fill=color)
    return image


def make_master() -> Image.Image:
    # Rounded-square background with a quiet vertical gradient.
    bg = gradient(SIZE, (42, 51, 80), (13, 15, 21))
    mask = rounded_mask(SIZE, 224)
    canvas = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    canvas.paste(bg, (0, 0), mask)

    draw = ImageDraw.Draw(canvas)

    # Soft top highlight.
    highlight = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    hdraw = ImageDraw.Draw(highlight)
    hdraw.ellipse((120, -320, 904, 420), fill=(120, 150, 255, 34))
    canvas.alpha_composite(highlight)

    # Chat bubble.
    bubble = (196, 268, 828, 724)
    draw.rounded_rectangle(bubble, radius=150, fill=(108, 140, 255, 255))
    # Tail.
    draw.polygon(
        [(300, 690), (300, 842), (452, 700)],
        fill=(108, 140, 255, 255),
    )
    # Inner sheen.
    sheen = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    sdraw = ImageDraw.Draw(sheen)
    sdraw.rounded_rectangle((236, 308, 788, 500), radius=110, fill=(255, 255, 255, 28))
    canvas.alpha_composite(sheen)

    # Three dots: the "thinking" mark.
    dot_y = 512
    for cx in (400, 512, 624):
        draw.ellipse((cx - 34, dot_y - 34, cx + 34, dot_y + 34), fill=(14, 17, 24, 255))

    # Small accent spark.
    draw.ellipse((728, 188, 812, 272), fill=(224, 164, 88, 255))
    draw.ellipse((748, 208, 792, 252), fill=(13, 15, 21, 255))

    return canvas


def main() -> None:
    ICONS.mkdir(exist_ok=True)
    master = make_master()
    master.save(ICONS / "icon.png")

    if ICONSET.exists():
        for child in ICONSET.iterdir():
            child.unlink()
    ICONSET.mkdir(exist_ok=True)

    # iconutil expects this exact naming scheme.
    variants = {
        "icon_16x16.png": 16,
        "icon_16x16@2x.png": 32,
        "icon_32x32.png": 32,
        "icon_32x32@2x.png": 64,
        "icon_128x128.png": 128,
        "icon_128x128@2x.png": 256,
        "icon_256x256.png": 256,
        "icon_256x256@2x.png": 512,
        "icon_512x512.png": 512,
        "icon_512x512@2x.png": 1024,
    }
    for name, size in variants.items():
        master.resize((size, size), Image.LANCZOS).save(ICONSET / name)

    print(f"wrote {ICONS / 'icon.png'} and {ICONSET}")


if __name__ == "__main__":
    main()
