"""Regenerate the iptables-config-tool icon set from one vector-like drawing."""
from PIL import Image, ImageDraw
from pathlib import Path

HERE = Path(__file__).parent
BASE, SS = 1024, 2  # master size and supersampling factor
SCALE = BASE * SS / BASE


def master() -> Image.Image:
    canvas = Image.new("RGBA", (BASE * SS, BASE * SS), (0, 0, 0, 0))
    d = ImageDraw.Draw(canvas)
    def p(v):
        return round(v * SCALE)

    # Rounded badge with a soft vertical blue gradient.
    badge = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    gradient = ImageDraw.Draw(badge)
    top, bottom = (0x32, 0x65, 0xDF), (0x16, 0x2F, 0x7A)
    for y in range(canvas.size[1]):
        t = y / canvas.size[1]
        color = tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,)
        gradient.line([(0, y), (canvas.size[0], y)], fill=color)
    mask = Image.new("L", canvas.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle([p(56), p(56), p(968), p(968)], radius=p(210), fill=255)
    canvas.paste(badge, (0, 0), mask)
    d = ImageDraw.Draw(canvas)

    # Two transfer arrows: request in (teal), reply out (white).
    d.rounded_rectangle([p(212), p(330), p(700), p(432)], radius=p(46), fill=(0x7E, 0xF5, 0xDD))
    d.polygon([(p(690), p(266)), (p(832), p(381)), (p(690), p(496))], fill=(0x7E, 0xF5, 0xDD))
    d.rounded_rectangle([p(324), p(592), p(812), p(694)], radius=p(46), fill=(255, 255, 255))
    d.polygon([(p(334), p(528)), (p(192), p(643)), (p(334), p(758))], fill=(255, 255, 255))

    # Small routing dots suggest NAT translation.
    for x, color in [(0x1E0, (0xA9, 0xC6, 0xFF)), (0x2C0, (0x7E, 0xF5, 0xDD))]:
        d.ellipse([p(x - 34), p(842), p(x + 34), p(910)], outline=color, width=p(16))
    return canvas


def sized(source: Image.Image, size: int) -> Image.Image:
    return source.resize((size, size), Image.LANCZOS)


source = master()
sized(source, 1024).save(HERE / "icon-1024.png")
sized(source, 256).save(HERE / "icon.png")
sized(source, 256).save(HERE / "iptables-config-tool.png")

iconset = HERE / "AppIcon.iconset"
iconset.mkdir(exist_ok=True)
for size in (16, 32, 128, 256, 512):
    sized(source, size).save(iconset / f"icon_{size}x{size}.png")
    sized(source, size * 2).save(iconset / f"icon_{size}x{size}@2x.png")

sized(source, 256).save(HERE / "icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
print("icon set written")
