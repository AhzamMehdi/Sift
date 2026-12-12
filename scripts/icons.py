"""Draws the Sift logo and writes every icon file the app uses.

    python scripts/icons.py

Needs Windows with Chrome or Edge (to rasterise the SVGs), Python 3 with Pillow, fontTools
and brotli (pip install pillow fonttools brotli), and `pnpm install` done: the name is set
in Inter, read from node_modules/@fontsource-variable/inter. Writes:

    src-tauri/icons/   sift.svg (master), icon.ico, icon.icns and the PNGs tauri.conf.json lists,
                       nsis-header.bmp and nsis-sidebar.bmp for the installer
    public/            icon-<px>.png for the About dialog and the Disk Analyzer empty state
    docs/brand/        sift-lockup.svg and sift-lockup-dark.svg (the mark on its tile, and the
                       name), social-preview.png for the GitHub repository
    site/assets/       sift.svg (the mark), sift-tile.svg (the mark on its tile), icon-64.png,
                       icon-256.png and social-preview.png for the website

The mark follows the design in Sift.png: four rounded tiles in the treemap's colours (video
purple, pictures orange, documents blue, code green) settling into a basket. The app icon is
the mark on its own, as Windows icons are; the brand lockup puts it on a white tile. Every
size is drawn on its own pixel grid so tile edges stay sharp; 16, 20, 24 and 32 px are
placed by hand.
"""
import base64, colorsys, io, math, pathlib, re, struct, subprocess, tempfile

from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent

TILE = dict(purple="#7e3df1", orange="#ec5a0e", blue="#2962e9", green="#1ba64e")
BASKET = "#8b95a5"         # the app icon: reads on light and dark taskbars
BASKET_SMALL = "#788293"   # 1 and 2 px lines at 16-32 px need a little more contrast
BASKET_ON_TILE = "#aab3c1"
BASKET_ON_DARK_TILE = "#9aa3b2"
INK = "#1f2229"

# The 256 px master, measured from the design and scaled to fill the icon.
# Tiles: in the left column a narrow tall tile (purple) over a wide short one (blue); in the
# right column a wide short tile (orange) over a narrow tall one (green).
X0, NARROW, GAP, WIDE = 53, 57.9, 17.1, 75.0      # x 53 to 203
Y0, TALL, SHORT = 29, 93.8, 57.9                  # y 29 to 197.8
TILE_R = 11
# Basket: arms from (17.3, 110.7) leaning in to a corner at (36.4, 219.7), mirrored, with
# the corners rounded at radius 23; a 14.5 px line with round caps.
ARM_TOP_X, ARM_TOP_Y, ARM_BOTTOM_X, BOTTOM_Y, CORNER_R, LINE = 17.3, 110.7, 36.4, 219.7, 23, 14.5
MARK_LEFT, MARK_RIGHT = ARM_TOP_X - LINE / 2, 256 - ARM_TOP_X + LINE / 2   # 10 to 246


def num(v):
    return f"{round(v, 3):g}"


def svg(n, body, defs=""):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{n}" height="{n}" viewBox="0 0 {n} {n}">'
            f'<defs>{defs}</defs>{body}</svg>\n')


def tiles(x0, narrow, gap, wide, y0, tall, short, r):
    """The four tiles as SVG rects."""
    rects = [("purple", x0, y0, narrow, tall), ("orange", x0 + narrow + gap, y0, wide, short),
             ("blue", x0, y0 + tall + gap, wide, short), ("green", x0 + wide + gap, y0 + short + gap, narrow, tall)]
    return "".join(f'<rect x="{num(x)}" y="{num(y)}" width="{num(w)}" height="{num(h)}" rx="{num(r)}" fill="{TILE[c]}"/>'
                   for c, x, y, w, h in rects)


def basket(n, top_x, top_y, bottom_x, bottom_y, r, line, color):
    """The basket as one stroked path, symmetric about the middle of an n-wide canvas."""
    dx, dy = top_x - bottom_x, top_y - bottom_y
    d = math.hypot(dx, dy)
    ux, uy = dx / d, dy / d
    ax, ay = bottom_x + ux * r, bottom_y + uy * r          # where the left corner starts
    p = (f"M{num(top_x)} {num(top_y)}L{num(ax)} {num(ay)}Q{num(bottom_x)} {num(bottom_y)} {num(bottom_x + r)} {num(bottom_y)}"
         f"H{num(n - bottom_x - r)}Q{num(n - bottom_x)} {num(bottom_y)} {num(n - ax)} {num(ay)}L{num(n - top_x)} {num(top_y)}")
    return (f'<path d="{p}" fill="none" stroke="{color}" stroke-width="{num(line)}" '
            f'stroke-linecap="round" stroke-linejoin="round"/>')


# --------------------------------------------------------------------------- small sizes
# tiles: x0, narrow, gap, wide, y0, tall, short, corner radius, in whole pixels;
# basket: arm x, top y, bottom y (line centres), corner radius, line width. Arms are upright
# here so they stay one or two crisp pixel columns.
SMALL = {
    16: dict(tiles=(3, 4, 1, 5, 2, 6, 4, .5), basket=(1.5, 7, 14.5, 1.5, 1)),
    20: dict(tiles=(4, 5, 1, 6, 3, 7, 5, .75), basket=(2.5, 9, 17.5, 2, 1)),
    24: dict(tiles=(5, 5, 2, 7, 3, 9, 5, 1), basket=(3, 10, 21, 2.5, 2)),
    32: dict(tiles=(7, 7, 2, 9, 4, 12, 7, 1.5), basket=(4, 14, 28, 3, 2)),
}


def icon(n):
    """The mark on an n-pixel grid: the app icon."""
    if n in SMALL:
        s = SMALL[n]
        bx, top, bottom, r, line = s["basket"]
        return svg(n, tiles(*s["tiles"]) + basket(n, bx, top, bx, bottom, r, line, BASKET_SMALL))
    k = n / 256
    gap = max(1, round(GAP * k))
    width, height = round((NARROW + GAP + WIDE) * k), round((TALL + GAP + SHORT) * k)
    narrow, tall = max(1, round(NARROW * k)), max(1, round(TALL * k))
    x0, y0 = (n - width) // 2, round(Y0 * k)
    line = max(1.5, round(LINE * k * 2) / 2) if n < 96 else LINE * k
    bottom = round(BOTTOM_Y * k - line / 2) + line / 2     # bottom line on whole pixels
    body = tiles(x0, narrow, gap, width - narrow - gap, y0, tall, height - tall - gap, max(.5, round(TILE_R * k * 2) / 2))
    body += basket(n, ARM_TOP_X * k, ARM_TOP_Y * k, ARM_BOTTOM_X * k, bottom, CORNER_R * k, line, BASKET)
    return svg(n, body)


def master(color):
    """The mark in 256 px master units, unsnapped, for drawing at any scale."""
    return (tiles(X0, NARROW, GAP, WIDE, Y0, TALL, SHORT, TILE_R)
            + basket(256, ARM_TOP_X, ARM_TOP_Y, ARM_BOTTOM_X, BOTTOM_Y, CORNER_R, LINE, color))


def tile(n, dark=False):
    """The mark on its rounded tile, as in the brand lockup."""
    k = n / 256
    pad = 8 * k                                     # room for the shadow
    p = n - 2 * pad
    # In the design the mark is 72% of the tile's width and sits 0.9% below its centre.
    s = 0.7176 * p / (MARK_RIGHT - MARK_LEFT)
    cx, cy = n / 2, n / 2 + 0.0086 * p
    fill, edge = ("#2a2d34", "rgba(255,255,255,.1)") if dark else ("#ffffff", "rgba(0,0,0,.07)")
    defs = ""
    shadow = ""
    if n >= 64:
        defs = ('<filter id="shadow" x="-20%" y="-20%" width="140%" height="150%">'
                f'<feDropShadow dx="0" dy="{num(4 * k)}" stdDeviation="{num(5 * k)}" flood-color="#000" flood-opacity=".10"/>'
                f'<feDropShadow dx="0" dy="{num(k)}" stdDeviation="{num(k)}" flood-color="#000" flood-opacity=".08"/></filter>')
        shadow = ' filter="url(#shadow)"'
    sw = max(1, 1.5 * k)
    body = (f'<rect x="{num(pad)}" y="{num(pad)}" width="{num(p)}" height="{num(p)}" rx="{num(.225 * p)}" fill="{fill}"{shadow}/>'
            f'<rect x="{num(pad + sw / 2)}" y="{num(pad + sw / 2)}" width="{num(p - sw)}" height="{num(p - sw)}" '
            f'rx="{num(.225 * p - sw / 2)}" fill="none" stroke="{edge}" stroke-width="{num(sw)}"/>'
            f'<g transform="translate({num(cx - 128 * s)} {num(cy - 128 * s)}) scale({num(s)})">'
            f'{master(BASKET_ON_DARK_TILE if dark else BASKET_ON_TILE)}</g>')
    return svg(n, body, defs)


# --------------------------------------------------------------------------- lockup
INTER = ROOT / "node_modules" / "@fontsource-variable" / "inter" / "files" / "inter-latin-wght-normal.woff2"
WEIGHT = 680   # the design's stroke is 18% of the cap height: between Inter SemiBold and Bold


def wordmark(text="Sift"):
    """The name in Inter, as one SVG path in font units."""
    try:
        import brotli  # noqa: F401  (fontTools needs it to read WOFF2)
    except ImportError:
        raise SystemExit("Install brotli (pip install brotli) to read the Inter font.")
    from fontTools.ttLib import TTFont
    from fontTools.varLib.instancer import instantiateVariableFont
    from fontTools.pens.svgPathPen import SVGPathPen
    from fontTools.pens.transformPen import TransformPen
    from fontTools.pens.boundsPen import BoundsPen

    f = instantiateVariableFont(TTFont(INTER), {"wght": WEIGHT})
    cmap, gs, hmtx = f.getBestCmap(), f.getGlyphSet(), f["hmtx"]
    names = [cmap[ord(ch)] for ch in text]
    d, x = [], 0
    for gname in names:
        pen = SVGPathPen(gs)
        gs[gname].draw(TransformPen(pen, (1, 0, 0, -1, x, 0)))
        d.append(pen.getCommands())
        x += hmtx[gname][0]
    first, last = BoundsPen(gs), BoundsPen(gs)
    gs[names[0]].draw(first)
    gs[names[-1]].draw(last)
    ink_right = x - hmtx[names[-1]][0] + last.bounds[2]
    return " ".join(d), f["OS/2"].sCapHeight, first.bounds[0], ink_right


def lockup(dark=False):
    """The tile and the name, as in the design: caps 52% of the tile, 23% of it apart."""
    d, cap, ink_left, ink_right = wordmark()
    plate = 240                                   # tile(256) is 240 px plus its shadow room
    s = 0.518 * plate / cap
    tx = 248 + 0.228 * plate - ink_left * s
    ty = 128 + cap * s / 2                        # caps centred on the tile
    w = round(tx + ink_right * s + 16)
    mark = tile(256, dark).replace("<svg ", '<svg x="0" y="0" ', 1).strip()
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="256" viewBox="0 0 {w} 256">'
            f'<title>Sift</title>{mark}'
            f'<path transform="translate({tx:.2f} {ty:.2f}) scale({s:.5f})" fill="{"#ffffff" if dark else INK}" d="{d}"/></svg>\n')


# --------------------------------------------------------------------------- rendering
def browser():
    for p in (r"C:\Program Files\Google\Chrome\Application\chrome.exe",
              r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"):
        if pathlib.Path(p).exists():
            return p
    raise SystemExit("Chrome or Edge is needed to rasterise the icons.")


def font_css():
    """Inter for the installer and social preview text, inlined so the page needs no files."""
    if not INTER.exists():
        raise SystemExit("Run pnpm install first: the Inter font comes from node_modules.")
    data = base64.b64encode(INTER.read_bytes()).decode()
    return f"@font-face{{font-family:'Inter';src:url(data:font/woff2;base64,{data}) format('woff2');font-weight:100 900}}"


def shoot(body, width, height, files=None):
    """Screenshot an HTML body at 1 device pixel per CSS pixel on a transparent page.
    files: extra files (name -> text) next to the page; icon-<n>.svg and tile-<n>.svg can be
    used for any n."""
    files = dict(files or {})
    for n in {int(m) for m in re.findall(r"icon-(\d+)\.svg", body)}:
        files.setdefault(f"icon-{n}.svg", icon(n))
    for n in {int(m) for m in re.findall(r"tile-(\d+)\.svg", body)}:
        files.setdefault(f"tile-{n}.svg", tile(n))
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        tmp = pathlib.Path(tmp)
        for name, text in files.items():
            (tmp / name).write_text(text, encoding="utf-8")
        style = f"<style>{font_css()}</style>" if "Inter" in body else ""
        (tmp / "page.html").write_text(
            f'<!doctype html><html><head><meta charset="utf-8">{style}</head><body style="margin:0">{body}</body></html>',
            encoding="utf-8")
        shot = tmp / "shot.png"
        subprocess.run([browser(), "--headless=new", "--disable-gpu", "--hide-scrollbars", "--disable-lcd-text",
                        "--force-device-scale-factor=1", "--default-background-color=00000000",
                        f"--user-data-dir={tmp / 'profile'}", f"--window-size={width},{height}",
                        f"--screenshot={shot}", (tmp / "page.html").as_uri()],
                       check=True, capture_output=True, timeout=120)
        return Image.open(shot).convert("RGBA")


def render(sizes):
    """Rasterise icon(n) for each size; returns {n: Image}."""
    sizes = sorted(set(sizes), reverse=True)
    width, gap = 2200, 8
    pos, x, y, row_h = {}, 0, 0, 0
    for n in sizes:                 # shelf packing
        if x + n > width:
            x, y, row_h = 0, y + row_h + gap, 0
        pos[n] = (x, y)
        x, row_h = x + n + gap, max(row_h, n)
    sheet = shoot("".join(f'<img src="icon-{n}.svg" style="position:absolute;left:{pos[n][0]}px;'
                          f'top:{pos[n][1]}px;width:{n}px;height:{n}px">' for n in sizes), width, y + row_h)
    out = {n: sheet.crop((x, y, x + n, y + n)) for n, (x, y) in pos.items()}
    if out[sizes[0]].getpixel((0, 0))[3] != 0:
        raise SystemExit("The browser did not render a transparent background.")
    return out


def png_bytes(im):
    buf = io.BytesIO()
    im.save(buf, "PNG", optimize=True)
    return buf.getvalue()


def write_ico(path, images):
    """ICO with one PNG-compressed frame per size, smallest first."""
    frames = [(n, png_bytes(images[n])) for n in sorted(images)]
    head = struct.pack("<HHH", 0, 1, len(frames))
    offset = 6 + 16 * len(frames)
    entries, data = b"", b""
    for n, blob in frames:
        entries += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(blob), offset + len(data))
        data += blob
    path.write_bytes(head + entries + data)


# --------------------------------------------------------------------------- artwork
def shade(hex_, dl):
    r, g, b = (int(hex_[i:i + 2], 16) / 255 for i in (1, 3, 5))
    h, l, s = colorsys.rgb_to_hls(r, g, b)
    r, g, b = colorsys.hls_to_rgb(h, max(0, min(1, l + dl)), s)
    return "#%02x%02x%02x" % tuple(round(v * 255) for v in (r, g, b))


# Treemap colours (light theme) from src/index.css.
CAT = dict(video="#aa50d9", audio="#fa3fad", image="#fc7d07", document="#1a78ff", archive="#d9c101",
           executable="#e6182c", code="#11b500", data="#109db4", system="#843d08", other="#bebebe")
# An illustrative drive: top-level folders, each holding files of several types.
DISK = [
    [("video", 15), ("image", 8), ("document", 5), ("audio", 4), ("archive", 3), ("code", 3), ("other", 2)],
    [("data", 9), ("executable", 5), ("video", 4), ("audio", 2)],
    [("system", 9), ("executable", 4), ("data", 3)],
    [("executable", 6), ("data", 4), ("code", 2), ("image", 2)],
    [("data", 3), ("archive", 2), ("other", 1)],
    [("document", 2), ("other", 2)],
]
FONT = "'Inter',sans-serif"


def squarify(values, x, y, w, h):
    """Squarified treemap rectangles for values sorted largest first."""
    scale = w * h / sum(values)
    areas, rects = [v * scale for v in values], []

    def worst(row, side):
        s = sum(row)
        return max(max(side * side * a / (s * s), s * s / (side * side * a)) for a in row)

    while areas:
        side = min(w, h)
        row = [areas.pop(0)]
        while areas and worst(row + [areas[0]], side) <= worst(row, side):
            row.append(areas.pop(0))
        s = sum(row)
        if w >= h:
            cw, cy = s / h, y
            for a in row:
                rects.append((x, cy, cw, a / cw)); cy += a / cw
            x, w = x + cw, w - cw
        else:
            rh, cx = s / w, x
            for a in row:
                rects.append((cx, y, a / rh, rh)); cx += a / rh
            y, h = y + rh, h - rh
    return rects


def treemap(w, h, group_gap=8, gap=3, radius=4, folders=None, files=None):
    """The illustrative drive as an SVG treemap, w x h; optionally only the largest folders and files."""
    groups = [sorted(g, key=lambda t: -t[1])[:files] for g in DISK]
    groups = sorted(([g, sum(v for _, v in g)] for g in groups), key=lambda g: -g[1])[:folders]
    defs = "".join(f'<linearGradient id="tm-{c}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{shade(v, .06)}"/>'
                   f'<stop offset="1" stop-color="{shade(v, -.05)}"/></linearGradient>' for c, v in CAT.items())
    rects = []
    for (gx, gy, gw, gh), (leaves, _) in zip(squarify([t for _, t in groups], 0, 0, w, h), groups):
        gx, gy, gw, gh = gx + group_gap / 2, gy + group_gap / 2, gw - group_gap, gh - group_gap
        for (x, y, tw, th), (cat, _) in zip(squarify([v for _, v in leaves], gx, gy, gw, gh), leaves):
            rects.append(f'<rect x="{x + gap / 2:.1f}" y="{y + gap / 2:.1f}" width="{max(0, tw - gap):.1f}" '
                         f'height="{max(0, th - gap):.1f}" rx="{radius}" fill="url(#tm-{cat})"/>')
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" style="display:block">'
            f'<defs>{defs}</defs>{"".join(rects)}</svg>')


def nsis_header():
    """150 x 57, left of the installer's page title, on the window's white."""
    return shoot(f'''<div style="position:relative;width:150px;height:57px;background:#fff">
<img src="icon-40.svg" style="position:absolute;left:10px;top:9px;width:40px;height:40px">
<div style="position:absolute;left:57px;top:0;height:57px;display:flex;align-items:center;
font:{WEIGHT} 23px {FONT};letter-spacing:-.02em;color:{INK}">Sift</div></div>''', 150, 57)


def nsis_sidebar():
    """164 x 314, beside the installer's Welcome and Finish pages."""
    return shoot(f'''<div style="position:relative;width:164px;height:314px;background:#eef1f5;overflow:hidden">
<img src="icon-80.svg" style="position:absolute;left:42px;top:44px;width:80px;height:80px">
<div style="position:absolute;left:0;right:0;top:130px;text-align:center;font:{WEIGHT} 27px {FONT};letter-spacing:-.02em;color:{INK}">Sift</div>
<div style="position:absolute;left:-5px;top:198px">{treemap(174, 124, group_gap=6, gap=3, radius=3, folders=4, files=3)}</div>
</div>''', 164, 314)


def social_preview():
    """1280 x 640 for the GitHub repository's social preview."""
    return shoot(f'''<div style="position:relative;width:1280px;height:640px;background:#f5f5f7;overflow:hidden">
<div style="position:absolute;left:88px;top:0;bottom:0;width:600px;display:flex;flex-direction:column;justify-content:center">
<img src="tile-160.svg" style="width:160px;height:160px;margin-left:-5px">
<div style="font:{WEIGHT} 120px/1 {FONT};color:{INK};margin-top:18px;letter-spacing:-.025em">Sift</div>
<div style="font:400 32px/1.3 {FONT};color:#3d3f45;margin-top:24px;letter-spacing:-.01em">Storage analysis for Windows 10 and 11</div>
<div style="font:400 21px/1.4 {FONT};color:#5c5f66;margin-top:14px">Disk Analyzer · Junk Cleaner · Apps · Duplicates · Startup</div>
</div>
<div style="position:absolute;left:712px;top:84px;width:640px;height:640px;box-sizing:border-box;padding:14px;
background:#fff;border-radius:18px;box-shadow:0 10px 40px rgba(0,0,0,.14),0 0 0 1px rgba(0,0,0,.06)">
{treemap(612, 612, group_gap=10, gap=4, radius=5)}</div>
</div>''', 1280, 640)


# --------------------------------------------------------------------------- main
ICO = [16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256]
ICNS = [16, 32, 64, 128, 256, 512, 1024]
PNGS = {"32x32.png": 32, "64x64.png": 64, "128x128.png": 128, "128x128@2x.png": 256, "icon.png": 512,
        "Square30x30Logo.png": 30, "Square44x44Logo.png": 44, "Square71x71Logo.png": 71,
        "Square89x89Logo.png": 89, "Square107x107Logo.png": 107, "Square142x142Logo.png": 142,
        "Square150x150Logo.png": 150, "Square284x284Logo.png": 284, "Square310x310Logo.png": 310,
        "StoreLogo.png": 50}
APP = [48, 60, 64, 72, 80, 96, 128]  # 48 and 64 px at 100, 125, 150 and 200% scaling


def main():
    icons, public, brand = ROOT / "src-tauri" / "icons", ROOT / "public", ROOT / "docs" / "brand"
    brand.mkdir(parents=True, exist_ok=True)
    im = render(ICO + ICNS + list(PNGS.values()) + APP)

    (icons / "sift.svg").write_text(icon(256), encoding="utf-8")
    write_ico(icons / "icon.ico", {n: im[n] for n in ICO})
    im[1024].save(icons / "icon.icns", append_images=[im[n] for n in ICNS if n != 1024])
    for name, n in PNGS.items():
        im[n].save(icons / name, optimize=True)
    for n in APP:
        im[n].save(public / f"icon-{n}.png", optimize=True)
    (brand / "sift-lockup.svg").write_text(lockup(), encoding="utf-8")
    (brand / "sift-lockup-dark.svg").write_text(lockup(dark=True), encoding="utf-8")
    nsis_header().convert("RGB").save(icons / "nsis-header.bmp")      # NSIS takes 24-bit BMP only
    nsis_sidebar().convert("RGB").save(icons / "nsis-sidebar.bmp")
    social_preview().convert("RGB").save(brand / "social-preview.png", optimize=True)

    site = ROOT / "site" / "assets"
    site.mkdir(parents=True, exist_ok=True)
    (site / "sift.svg").write_text(icon(256), encoding="utf-8")
    (site / "sift-tile.svg").write_text(tile(256), encoding="utf-8")
    im[64].save(site / "icon-64.png", optimize=True)
    im[256].save(site / "icon-256.png", optimize=True)
    (site / "social-preview.png").write_bytes((brand / "social-preview.png").read_bytes())
    print("Icons written.")


if __name__ == "__main__":
    main()
