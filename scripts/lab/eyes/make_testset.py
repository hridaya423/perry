#!/usr/bin/env python3
"""Draw 24 synthetic Mac-like screenshots with known target boxes. Usage: make_testset.py OUTDIR"""
import json, math, random, sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

FONT = "/System/Library/Fonts/Helvetica.ttc"
SMALL, BIG = (1440, 900), (2560, 1600)


class Screen:
    def __init__(self, size, title, dark=False):
        self.W, self.H = size
        self.s = 1.0 if self.W == 1440 else 1.6
        self.w, self.h = self.W / self.s, self.H / self.s
        self.dark = dark
        self.fg = (235, 235, 240) if dark else (40, 40, 45)
        self.img = Image.new("RGB", size, (30, 30, 34) if dark else (250, 250, 251))
        self.d = ImageDraw.Draw(self.img)
        self.rect((0, 0, self.w, 52), (44, 44, 50) if dark else (236, 236, 238))
        for i, c in enumerate([(255, 95, 87), (254, 188, 46), (40, 200, 64)]):
            self.ellipse((14 + i * 20, 20, 26 + i * 20, 32), c)
        self.text((90, 18), title, 14)

    def p(self, v):
        return [x * self.s for x in v]

    def rect(self, box, fill=None, outline=None, r=0, width=1):
        self.d.rounded_rectangle(self.p(box), r * self.s, fill, outline, max(1, round(width * self.s)))

    def ellipse(self, box, fill=None, outline=None, width=1):
        self.d.ellipse(self.p(box), fill, outline, max(1, round(width * self.s)))

    def line(self, pts, fill=None, width=2):
        self.d.line(self.p(pts), fill or self.fg, max(1, round(width * self.s)), joint="curve")

    def poly(self, pts, fill=None, outline=None):
        self.d.polygon(self.p(pts), fill, outline)

    def text(self, xy, t, size=13, fill=None):
        self.d.text(self.p(xy), t, fill or self.fg, ImageFont.truetype(FONT, round(size * self.s)))

    def px(self, box):
        return [round(v) for v in self.p(box)]


def icon(sc, name, x, y, c=None):
    """18x18 glyph with its top left at x,y."""
    c = c or sc.fg
    L, R, E, P = sc.line, sc.rect, sc.ellipse, sc.poly
    if name == "trash":
        L((x + 2, y + 4, x + 16, y + 4), c); L((x + 6, y + 2, x + 12, y + 2), c)
        L((x + 4, y + 4, x + 5, y + 17, x + 13, y + 17, x + 14, y + 4), c); L((x + 9, y + 7, x + 9, y + 14), c, 1)
    elif name == "search":
        E((x + 1, y + 1, x + 12, y + 12), outline=c, width=2); L((x + 11, y + 11, x + 17, y + 17), c)
    elif name == "share":
        L((x + 4, y + 7, x + 3, y + 7, x + 3, y + 17, x + 15, y + 17, x + 15, y + 7, x + 14, y + 7), c)
        L((x + 9, y + 1, x + 9, y + 11), c); L((x + 5, y + 5, x + 9, y + 1, x + 13, y + 5), c)
    elif name == "download":
        L((x + 2, y + 17, x + 16, y + 17), c); L((x + 9, y + 1, x + 9, y + 12), c); L((x + 5, y + 8, x + 9, y + 12, x + 13, y + 8), c)
    elif name == "gear":
        for a in range(0, 360, 45):
            r = math.radians(a)
            L((x + 9 + 5 * math.cos(r), y + 9 + 5 * math.sin(r), x + 9 + 9 * math.cos(r), y + 9 + 9 * math.sin(r)), c, 3)
        E((x + 3, y + 3, x + 15, y + 15), outline=c, width=2); E((x + 7, y + 7, x + 11, y + 11), outline=c)
    elif name == "plus":
        L((x + 9, y + 2, x + 9, y + 16), c); L((x + 2, y + 9, x + 16, y + 9), c)
    elif name == "minus":
        L((x + 2, y + 9, x + 16, y + 9), c)
    elif name == "star":
        P([v for i in range(10) for v in (x + 9 + (9 if i % 2 == 0 else 4) * math.sin(i * math.pi / 5), y + 9 - (9 if i % 2 == 0 else 4) * math.cos(i * math.pi / 5))], outline=c)
    elif name == "bell":
        L((x + 2, y + 14, x + 4, y + 12, x + 4, y + 6, x + 7, y + 2, x + 11, y + 2, x + 14, y + 6, x + 14, y + 12, x + 16, y + 14, x + 2, y + 14), c)
        E((x + 7, y + 14, x + 11, y + 18), c)
    elif name == "folder":
        L((x + 1, y + 4, x + 7, y + 4, x + 9, y + 6, x + 17, y + 6, x + 17, y + 16, x + 1, y + 16, x + 1, y + 4), c)
    elif name == "lock":
        R((x + 3, y + 8, x + 15, y + 17), c, r=2); sc.d.arc(sc.p((x + 5, y + 1, x + 13, y + 13)), 180, 360, c, round(2 * sc.s))
    elif name == "pencil":
        L((x + 2, y + 16, x + 3, y + 12, x + 13, y + 2, x + 16, y + 5, x + 6, y + 15, x + 2, y + 16), c)
    elif name == "heart":
        P((x + 9, y + 16, x + 1, y + 8, x + 1, y + 4, x + 4, y + 2, x + 7, y + 3, x + 9, y + 6, x + 11, y + 3, x + 14, y + 2, x + 17, y + 4, x + 17, y + 8), outline=c)
    elif name == "scissors":
        E((x + 1, y + 11, x + 7, y + 17), outline=c, width=2); E((x + 11, y + 11, x + 17, y + 17), outline=c, width=2)
        L((x + 6, y + 12, x + 14, y + 1), c); L((x + 12, y + 12, x + 4, y + 1), c)
    elif name == "play":
        P((x + 4, y + 2, x + 16, y + 9, x + 4, y + 16), c)
    elif name == "undo":
        L((x + 7, y + 2, x + 2, y + 7, x + 7, y + 12), c); L((x + 2, y + 7, x + 12, y + 7, x + 16, y + 11, x + 14, y + 16), c)


def toolbar(sc, names, x0, y=12):
    boxes = {}
    for i, n in enumerate(names):
        x = x0 + i * 40
        icon(sc, n, x + 7, y + 5)
        boxes[n] = sc.px((x, y, x + 32, y + 28))
    return boxes


def files_app(size, names, dark=False):
    sc = Screen(size, "Documents", dark)
    boxes = toolbar(sc, names, sc.w - 40 * len(names) - 16)
    sc.rect((0, 52, 210, sc.h), (38, 38, 43) if dark else (242, 242, 244))
    for i, t in enumerate(["Recents", "Applications", "Desktop", "Documents", "Pictures", "Music"]):
        sc.text((20, 70 + i * 28), t)
    rng = random.Random(len(names))
    for r in range(int((sc.h - 100) // 110)):
        for c in range(int((sc.w - 250) // 130)):
            x, y = 250 + c * 130, 80 + r * 110
            sc.rect((x, y, x + 60, y + 70), rng.choice([(120, 170, 230), (200, 200, 205), (240, 200, 110)]), r=4)
            sc.text((x, y + 76), f"{rng.choice(['Report', 'Draft', 'Scan', 'Notes', 'Budget'])} {r}{c}", 12)
    return sc, boxes


def canvas_app(size, shapes, tools):
    sc = Screen(size, "Untitled, Sketchpad")
    tb = toolbar(sc, tools, 320)
    sc.rect((0, 52, 56, sc.h), (236, 236, 238))
    for i in range(7):
        sc.rect((14, 70 + i * 44, 42, 98 + i * 44), outline=(90, 90, 95), r=14 if i % 2 else 3)
    sc.rect((sc.w - 240, 52, sc.w, sc.h), (242, 242, 244))
    for i, t in enumerate(["Position", "Size", "Fill", "Stroke", "Effects", "Export"]):
        sc.text((sc.w - 220, 74 + i * 60), t, 13)
        sc.rect((sc.w - 220, 96 + i * 60, sc.w - 30, 118 + i * 60), (255, 255, 255), (210, 210, 214), r=4)
    boxes = {}
    cw, ch = sc.w - 296, sc.h - 52
    for key, kind, fx, fy, r, color in shapes:
        x, y = 56 + fx * cw, 52 + fy * ch
        box = (x - r, y - r, x + r, y + r)
        if kind == "circle":
            sc.ellipse(box, color)
        elif kind == "square":
            sc.rect(box, color)
        elif kind == "triangle":
            sc.poly((x, y - r, x + r, y + r, x - r, y + r), color)
        elif kind == "text":
            box = (x - r * 2, y - 14, x + r * 2, y + 14)
            sc.text((box[0], box[1] + 4), "Spring Launch", 24)
        boxes[key] = sc.px(box)
    return sc, {**tb, **boxes}


def map_app(size, pins):
    sc = Screen(size, "Maps")
    boxes = {}
    sc.rect((0, 52, sc.w, sc.h), (232, 236, 224))
    W, H = sc.w, sc.h - 52
    X, Y = lambda f: f * W, lambda f: 52 + f * H
    sc.ellipse((X(.62), Y(.55), X(.84), Y(.86)), (160, 200, 240)); boxes["lake"] = sc.px((X(.64), Y(.58), X(.82), Y(.83)))
    sc.rect((X(.08), Y(.12), X(.28), Y(.40)), (186, 224, 170), r=20); boxes["park"] = sc.px((X(.08), Y(.12), X(.28), Y(.40)))
    for f in (.18, .47, .72):
        sc.line((0, Y(f), W, Y(f + .05)), (255, 255, 255), 10)
    for f in (.33, .57, .90):
        sc.line((X(f), 52, X(f - .06), sc.h), (255, 255, 255), 10)
    sc.line((0, Y(.95), X(.45), Y(.55), W, Y(.30)), (250, 205, 90), 14)
    for key, fx, fy, color, label in pins:
        x, y = X(fx), Y(fy)
        sc.poly((x, y, x - 9, y - 18, x + 9, y - 18), color); sc.ellipse((x - 11, y - 34, x + 11, y - 12), color)
        sc.ellipse((x - 4, y - 27, x + 4, y - 19), (255, 255, 255))
        sc.text((x + 14, y - 30), label, 13)
        boxes[key] = sc.px((x - 11, y - 34, x + 11, y))
    for name, y in (("plus", sc.h - 130), ("minus", sc.h - 94)):
        sc.rect((sc.w - 60, y, sc.w - 24, y + 34), (255, 255, 255), (190, 190, 195), r=6)
        icon(sc, name, sc.w - 51, y + 8)
        boxes[name] = sc.px((sc.w - 60, y, sc.w - 24, y + 34))
    return sc, boxes


MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug"]


def chart_app(size, values, line=False):
    sc = Screen(size, "Revenue 2026")
    boxes = toolbar(sc, ["share", "download", "gear"], sc.w - 140)
    x0, x1, y0, y1 = 100, sc.w - 80, 110, sc.h - 90
    for i in range(6):
        y = y1 - i * (y1 - y0) / 5
        sc.line((x0, y, x1, y), (220, 220, 224), 1)
        sc.text((x0 - 40, y - 7), f"{i * 20}k", 12)
    step = (x1 - x0) / len(values)
    pts = []
    for i, v in enumerate(values):
        x, y = x0 + i * step + step / 2, y1 - v / 100 * (y1 - y0)
        sc.text((x - 12, y1 + 12), MONTHS[i], 13)
        pts += [x, y]
        if not line:
            sc.rect((x - step * .3, y, x + step * .3, y1), (80, 130, 230))
            boxes[MONTHS[i]] = sc.px((x - step * .3, y, x + step * .3, y1))
    if line:
        sc.line(pts, (80, 130, 230), 3)
        for i in range(len(values)):
            x, y = pts[2 * i], pts[2 * i + 1]
            sc.ellipse((x - 5, y - 5, x + 5, y + 5), (80, 130, 230))
            boxes[MONTHS[i]] = sc.px((x - 12, y - 12, x + 12, y + 12))
    return sc, boxes


NAMES = ["Priya Shah", "Omar Reyes", "Lin Wei", "Ada Obi", "Jonas Berg", "Mei Tanaka", "Sam Cole", "Ivana Petrov", "Luis Vega", "Nora Haddad"]


def table_app(size):
    sc = Screen(size, "Invoices")
    rng = random.Random(7)
    cols = ["Invoice", "Client", "Issued", "Due date", "Amount", "Status", "Owner"]
    cw = (sc.w - 40) / len(cols)
    boxes = {}
    for c, t in enumerate(cols):
        x = 20 + c * cw
        sc.rect((x, 62, x + cw, 86), (228, 228, 232), (200, 200, 205))
        sc.text((x + 8, 68), t, 12)
        boxes["head:" + t] = sc.px((x, 62, x + cw, 86))
    for r in range(int((sc.h - 100) // 24)):
        y = 86 + r * 24
        if r % 2:
            sc.rect((20, y, sc.w - 20, y + 24), (241, 243, 247))
        inv = f"INV-{1030 + r}"
        client = NAMES[r] if r < len(NAMES) else f"{rng.choice(NAMES).split()[0]} {rng.choice('KMRTZ')}."
        cells = [inv, client, f"{rng.randint(1, 28)} Oct", f"{rng.randint(1, 28)} Nov", f"${rng.randint(100, 9999):,}.00", rng.choice(["Paid", "Open", "Overdue"]), rng.choice(["HA", "KD", "MR"])]
        for c, t in enumerate(cells):
            x = 20 + c * cw
            sc.text((x + 8, y + 5), t, 12)
            for key in (inv, client):
                boxes[f"{key}:{cols[c]}"] = sc.px((x, y, x + cw, y + 24))
    return sc, boxes


def video_app(size, subtitles=False):
    sc = Screen(size, "Holiday cut, Video Editor", dark=True)
    boxes = toolbar(sc, ["undo", "share", "gear"], sc.w - 140)
    sc.rect((sc.w * .2, 70, sc.w * .8, sc.h * .52), (12, 12, 14))
    sc.ellipse((sc.w * .46, sc.h * .2, sc.w * .54, sc.h * .2 + sc.w * .08), (230, 170, 90))
    y = sc.h * .55
    for i, n in enumerate(["play", "scissors", "pencil", "trash", "lock"]):
        x = 110 + i * 44
        icon(sc, n, x + 7, y + 5)
        boxes[n] = sc.px((x, y, x + 32, y + 28))
    top = y + 50
    for i in range(int((sc.w - 120) // 90)):
        sc.text((110 + i * 90, top - 14), f"0:{i * 5:02d}", 11, (150, 150, 160))
    tracks = ["V2", "V1", "A1", "A2"] + (["Subs"] if subtitles else [])
    for i, t in enumerate(tracks):
        sc.text((30, top + 12 + i * 50), t, 13)
        sc.line((100, top + 46 + i * 50, sc.w - 20, top + 46 + i * 50), (70, 70, 76), 1)
    span = sc.w - 140

    def clip(key, track, a, b, color, label=""):
        box = (100 + a * span, top + 4 + track * 50, 100 + b * span, top + 42 + track * 50)
        sc.rect(box, color, r=5)
        sc.text((box[0] + 6, box[1] + 4), label, 11, (255, 255, 255))
        boxes[key] = sc.px(box)
        return box

    clip("title", 0, .12, .24, (150, 90, 200), "Title card")
    for k, a, b, n in (("beach", 0, .28, "beach.mov"), ("dinner", .29, .55, "dinner.mov"), ("drone", .56, .83, "drone.mov")):
        clip(k, 1, a, b, (60, 110, 190), n)
    for k, track, a, b, color in (("voice", 2, .05, .45, (60, 150, 100)), ("music", 3, 0, .9, (190, 130, 50))):
        box = clip(k, track, a, b, color, "voiceover.wav" if k == "voice" else "music.mp3")
        x = box[0] + 8
        rng = random.Random(track)
        while x < box[2] - 4:
            amp = rng.uniform(2, 11)
            sc.line((x, box[1] + 26 - amp, x, box[1] + 26 + amp), (240, 240, 240), 1)
            x += 5
    hx = 100 + .41 * span
    sc.line((hx, top - 16, hx, top + len(tracks) * 50), (255, 70, 60), 2)
    sc.poly((hx - 8, top - 22, hx + 8, top - 22, hx, top - 10), (255, 70, 60))
    boxes["playhead"] = sc.px((hx - 8, top - 22, hx + 8, top + len(tracks) * 50))
    return sc, boxes


def cases():
    red, blue, green, gold = (225, 60, 60), (60, 110, 230), (50, 170, 90), (240, 180, 40)
    shapes = [("circle", "circle", .2, .3, 50, blue), ("triangle", "triangle", .55, .25, 55, red), ("square", "square", .75, .6, 45, gold),
              ("green", "square", .3, .72, 18, green), ("title", "text", .3, .56, 60, None), ("redcircle", "circle", .55, .7, 30, red)]
    pins = [("museum", .22, .62, red, "City Museum"), ("cafe", .48, .34, blue, "Blue Cafe"), ("station", .76, .24, green, "North Station")]
    icons_a = ["plus", "folder", "share", "trash", "gear", "search"]
    icons_b = ["heart", "bell", "download", "lock", "pencil", "star"]
    T = "toolbar"
    return [
        (T, lambda: files_app(SMALL, icons_a), "delete the selected file", "trash"),
        (T, lambda: files_app(BIG, icons_b, True), "the notifications button", "bell"),
        (T, lambda: files_app(BIG, icons_a), "open the settings", "gear"),
        (T, lambda: files_app(SMALL, icons_b), "the print button", None),
        ("canvas", lambda: canvas_app(SMALL, shapes, ["undo", "pencil", "share"]), "the red triangle on the canvas", "triangle"),
        ("canvas", lambda: canvas_app(BIG, shapes, ["undo", "pencil", "share"]), "the small green square", "green"),
        ("canvas", lambda: canvas_app(BIG, shapes, ["undo", "pencil", "share"]), "undo my last change", "undo"),
        ("canvas", lambda: canvas_app(SMALL, shapes, ["undo", "pencil", "share"]), "the purple star shape on the canvas", None),
        ("map", lambda: map_app(SMALL, pins), "the pin for the museum", "museum"),
        ("map", lambda: map_app(BIG, pins), "zoom out the map", "minus"),
        ("map", lambda: map_app(BIG, pins), "the lake", "lake"),
        ("map", lambda: map_app(SMALL, pins), "the pin for the airport", None),
        ("chart", lambda: chart_app(SMALL, [34, 52, 41, 88, 60, 47, 71, 55]), "the bar with the highest revenue", "Apr"),
        ("chart", lambda: chart_app(BIG, [64, 52, 31, 58, 70, 47, 61, 75]), "March's bar", "Mar"),
        ("chart", lambda: chart_app(BIG, [40, 45, 62, 50, 38, 82, 66, 59], True), "the peak of the line", "Jun"),
        ("chart", lambda: chart_app(SMALL, [34, 52, 41, 88, 60, 47, 71, 55]), "the bar for December", None),
        ("table", lambda: table_app(SMALL), "the status of invoice INV-1043", "INV-1043:Status"),
        ("table", lambda: table_app(BIG), "the amount Lin Wei owes", "Lin Wei:Amount"),
        ("table", lambda: table_app(BIG), "sort the table by due date", "head:Due date"),
        ("table", lambda: table_app(SMALL), "the row for invoice INV-2099", None),
        ("video", lambda: video_app(SMALL), "split the clip at the playhead", "scissors"),
        ("video", lambda: video_app(BIG), "the background music clip", "music"),
        ("video", lambda: video_app(BIG), "the dinner video clip on the timeline", "dinner"),
        ("video", lambda: video_app(SMALL), "the subtitle track's first caption", None),
    ]


if __name__ == "__main__":
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    manifest = []
    for i, (kind, build, request, key) in enumerate(cases()):
        sc, boxes = build()
        name = f"{i:02d}-{kind}.png"
        sc.img.save(out / name)
        manifest.append({"image": name, "kind": kind, "size": list(sc.img.size), "request": request, "box": boxes[key] if key else None})
    (out / "manifest.json").write_text(json.dumps(manifest, indent=1))
    print(len(manifest), "cases,", sum(m["box"] is None for m in manifest), "absent")
