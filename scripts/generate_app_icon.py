from __future__ import annotations

from argparse import ArgumentParser
from pathlib import Path

from PIL import Image, ImageDraw


ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "src-tauri" / "icons"

NAVY = (15, 59, 130, 255)
WHITE = (248, 250, 252, 255)
BLUE = (37, 99, 235, 255)
SKY = (32, 183, 229, 255)

APP_SIZE = 1024
TRAY_SIZE = 256
SCALE = 4


def box(values: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    return tuple(value * SCALE for value in values)


def rounded(
    draw: ImageDraw.ImageDraw,
    values: tuple[int, int, int, int],
    radius: int,
    fill: tuple[int, int, int, int],
) -> None:
    draw.rounded_rectangle(box(values), radius=radius * SCALE, fill=fill)


def circle(
    draw: ImageDraw.ImageDraw,
    center: tuple[int, int],
    radius: int,
    fill: tuple[int, int, int, int],
) -> None:
    x, y = center
    draw.ellipse(box((x - radius, y - radius, x + radius, y + radius)), fill=fill)


def draw_app_mark(draw: ImageDraw.ImageDraw) -> None:
    rounded(draw, (184, 668, 816, 708), 20, NAVY)
    draw.ellipse(box((142, 644, 214, 716)), fill=WHITE, outline=NAVY, width=22 * SCALE)
    draw.ellipse(box((786, 644, 858, 716)), fill=WHITE, outline=NAVY, width=22 * SCALE)

    rounded(draw, (230, 190, 730, 292), 12, NAVY)
    rounded(draw, (426, 238, 542, 682), 12, NAVY)

    curve = [(470, 665), (500, 650), (520, 590), (545, 540), (575, 525), (610, 550), (648, 598)]
    draw.line([(x * SCALE, y * SCALE) for x, y in curve], fill=SKY, width=30 * SCALE, joint="curve")
    draw.polygon(
        [(620 * SCALE, 568 * SCALE), (653 * SCALE, 603 * SCALE), (608 * SCALE, 605 * SCALE)],
        fill=SKY,
    )


def draw_tray_mark(draw: ImageDraw.ImageDraw) -> None:
    # The 256-unit canvas uses 16 units per pixel at Windows' smallest tray size.
    # Leave one pixel between the T and the route so they stay distinct at 16px.
    rounded(draw, (42, 44, 214, 82), 14, WHITE)
    rounded(draw, (107, 62, 149, 157), 11, WHITE)

    route = (106, 246, 255, 255)
    rounded(draw, (56, 178, 208, 202), 12, route)
    circle(draw, (55, 190), 23, route)
    for y in (160, 220):
        draw.line(box((177, y, 208, 190)), fill=route, width=24 * SCALE)
        circle(draw, (177, y), 12, route)
    circle(draw, (208, 190), 12, route)


def build_app_icon(size: int = APP_SIZE) -> Image.Image:
    canvas = APP_SIZE * SCALE
    image = Image.new("RGBA", (canvas, canvas), (0, 0, 0, 0))
    draw_app_mark(ImageDraw.Draw(image))
    return image.resize((size, size), Image.Resampling.LANCZOS)


def build_tray_icon(size: int = TRAY_SIZE) -> Image.Image:
    canvas = TRAY_SIZE * SCALE
    gradient = Image.linear_gradient("L").resize((canvas, canvas))
    image = Image.composite(Image.new("RGBA", gradient.size, NAVY), Image.new("RGBA", gradient.size, BLUE), gradient)
    mask = Image.new("L", gradient.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, canvas - 1, canvas - 1), radius=62 * SCALE, fill=255)
    image.putalpha(mask)
    draw_tray_mark(ImageDraw.Draw(image))
    return image.resize((size, size), Image.Resampling.LANCZOS)


def save_windows_store_logos(app: Image.Image) -> None:
    mapping = {
        "Square30x30Logo.png": 30,
        "Square44x44Logo.png": 44,
        "Square71x71Logo.png": 71,
        "Square89x89Logo.png": 89,
        "Square107x107Logo.png": 107,
        "Square142x142Logo.png": 142,
        "Square150x150Logo.png": 150,
        "Square284x284Logo.png": 284,
        "Square310x310Logo.png": 310,
        "StoreLogo.png": 50,
    }
    for name, size in mapping.items():
        app.resize((size, size), Image.Resampling.LANCZOS).save(OUT / name)


def save_app_icons() -> None:
    app = build_app_icon()
    app.save(OUT / "icon-source.png")
    app.save(OUT / "icon.png")
    app.resize((32, 32), Image.Resampling.LANCZOS).save(OUT / "32x32.png")
    app.resize((64, 64), Image.Resampling.LANCZOS).save(OUT / "64x64.png")
    app.resize((128, 128), Image.Resampling.LANCZOS).save(OUT / "128x128.png")
    app.resize((256, 256), Image.Resampling.LANCZOS).save(OUT / "128x128@2x.png")
    app.save(
        OUT / "icon.ico",
        sizes=[(16, 16), (20, 20), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    app.save(OUT / "icon.icns")
    save_windows_store_logos(app)


def save_tray_icons() -> None:
    tray = build_tray_icon()
    tray.save(OUT / "tray-icon.png")
    tray.save(
        OUT / "tray-icon.ico",
        sizes=[(16, 16), (20, 20), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )


def main() -> None:
    parser = ArgumentParser(description="Generate TunnelDesk desktop icons")
    parser.add_argument("--tray-only", action="store_true", help="Only regenerate the tray PNG and ICO")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    if not args.tray_only:
        save_app_icons()
    save_tray_icons()
    print(OUT)


if __name__ == "__main__":
    main()
