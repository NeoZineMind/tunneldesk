from __future__ import annotations

from argparse import ArgumentParser
from pathlib import Path

from PIL import Image, ImageDraw


ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "src-tauri" / "icons"

NAVY = (15, 59, 130, 255)
WHITE = (248, 250, 252, 255)
SKY = (32, 183, 229, 255)

APP_SIZE = 1024
TRAY_SIZE = 256
TRAY_SIZES = (16, 20, 24, 28, 32, 36, 40, 48, 64, 96, 128, TRAY_SIZE)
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


def draw_tray_mark(draw: ImageDraw.ImageDraw, dark: bool) -> None:
    # Keep the desktop silhouette, with a heavier route and larger endpoints
    # on the 16 px grid. The background is the taskbar itself.
    ink = (168, 211, 255, 255) if dark else NAVY
    accent = (39, 210, 250, 255) if dark else (0, 166, 214, 255)
    dot = (20, 53, 95, 255) if dark else WHITE
    rounded(draw, (32, 24, 208, 63), 6, ink)
    rounded(draw, (99, 43, 141, 202), 4, ink)
    rounded(draw, (32, 190, 224, 212), 11, ink)
    for x in (32, 224):
        circle(draw, (x, 201), 26, ink)
        circle(draw, (x, 201), 10, dot)

    # Cubic Bézier from the stem to the arrowhead.
    curve = []
    for step in range(49):
        t = step / 48
        u = 1 - t
        x = u**3 * 119 + 3 * t * u**2 * 140 + 3 * t**2 * u * 140 + t**3 * 198
        y = u**3 * 187 + 3 * t * u**2 * 178 + 3 * t**2 * u * 68 + t**3 * 135
        curve.append((round(x * SCALE), round(y * SCALE)))
    draw.line(curve, fill=accent, width=19 * SCALE, joint="curve")
    circle(draw, (119, 187), 9, accent)
    head = [(175, 151), (215, 152), (215, 111)]
    draw.polygon([(x * SCALE, y * SCALE) for x, y in head], fill=accent)


def build_app_icon(size: int = APP_SIZE) -> Image.Image:
    canvas = APP_SIZE * SCALE
    image = Image.new("RGBA", (canvas, canvas), (0, 0, 0, 0))
    draw_app_mark(ImageDraw.Draw(image))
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
    canvas = TRAY_SIZE * SCALE
    for dark, name in ((False, "tray-icon"), (True, "tray-icon-dark")):
        image = Image.new("RGBA", (canvas, canvas))
        draw_tray_mark(ImageDraw.Draw(image), dark)
        frames = [image.resize((n, n), Image.Resampling.LANCZOS) for n in TRAY_SIZES]
        frames[-1].save(OUT / f"{name}.png")
        frames[-1].save(
            OUT / f"{name}.ico",
            sizes=[frame.size for frame in frames],
            append_images=frames[:-1],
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
