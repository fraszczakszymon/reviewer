"""The page's link preview image, docs/assets/og.png (1200×630): name, headline and a hunk.

Usage: python3 scripts/og-image.py docs/assets/og.png docs/assets/icon.png (needs Pillow; uses
macOS's SF fonts)."""
import sys
from PIL import Image, ImageDraw, ImageFilter, ImageFont

W, H = 1200, 630
BG = (13, 14, 18)
FG = (236, 236, 241)
MUTED = (162, 163, 173)
SUBTLE = (111, 113, 128)
CARD = (24, 26, 33)
LINE = (44, 46, 56)
SANS = "/System/Library/Fonts/SFNS.ttf"
MONO = "/System/Library/Fonts/SFNSMono.ttf"


def font(path, size, weight):
    f = ImageFont.truetype(path, size)
    f.set_variation_by_name(weight)
    return f


out, icon_path = sys.argv[1], sys.argv[2]
img = Image.new("RGB", (W, H), BG)

# Soft glows, as on the page: blue top left, violet right.
glow = Image.new("RGB", (W, H), (0, 0, 0))
g = ImageDraw.Draw(glow)
g.ellipse((-260, -320, 520, 360), fill=(30, 70, 150))
g.ellipse((760, 120, 1440, 760), fill=(70, 45, 120))
glow = glow.filter(ImageFilter.GaussianBlur(160))
img = Image.blend(img, glow, 0.35)
d = ImageDraw.Draw(img)

# Brand: icon and name.
icon = Image.open(icon_path).convert("RGBA").resize((64, 64), Image.LANCZOS)
img.paste(icon, (72, 72), icon)
d.text((152, 104), "Reviewer", font=font(SANS, 34, b"Semibold"), fill=FG, anchor="lm")

# Headline: "Review pull requests" and a gradient "hunk by hunk".
head = font(SANS, 64, b"Bold")
d.text((72, 236), "Review pull requests", font=head, fill=FG, anchor="ls")
text = "hunk by hunk"
box = d.textbbox((72, 316), text, font=head, anchor="ls")
grad = Image.new("RGB", (box[2] - box[0], box[3] - box[1]))
stops = [(156, 194, 255), (199, 168, 255), (142, 227, 176)]
for x in range(grad.width):
    t = x / max(1, grad.width - 1)
    a, b, u = (stops[0], stops[1], t / 0.55) if t < 0.55 else (stops[1], stops[2], (t - 0.55) / 0.45)
    color = tuple(round(a[i] + (b[i] - a[i]) * u) for i in range(3))
    ImageDraw.Draw(grad).line([(x, 0), (x, grad.height)], fill=color)
mask = Image.new("L", img.size, 0)
ImageDraw.Draw(mask).text((72, 316), text, font=head, fill=255, anchor="ls")
img.paste(grad, (box[0], box[1]), mask.crop(box))

# What it is, and the facts.
d.text((72, 384), "An offline-first macOS app for GitHub reviews.", font=font(SANS, 27, b"Regular"), fill=MUTED, anchor="ls")
d.text((72, 430), "Viewed hunks stay viewed after a rebase.", font=font(SANS, 27, b"Regular"), fill=MUTED, anchor="ls")
d.text((72, 558), "Free and open source  ·  macOS  ·  fraszczakszymon.github.io/reviewer", font=font(SANS, 20, b"Medium"), fill=SUBTLE, anchor="ls")

# A hunk on the right: removed and added lines, as the app draws them.
x0, y0, x1 = 752, 178, 1132
rows = [
    ("hunk", "@@ -35,3 +40,6 @@ Plant"),
    ("ctx", "  days = self.interval"),
    ("del", "- return last + days"),
    ("add", "+ if is_winter(last):"),
    ("add", "+     days *= 2"),
    ("add", "+ return last + days"),
]
row_h = 36
y1 = y0 + 44 + row_h * len(rows) + 16
d.rounded_rectangle((x0, y0, x1, y1), radius=16, fill=CARD, outline=LINE, width=2)
dots = [(255, 95, 87), (254, 188, 46), (40, 200, 64)]
for i, c in enumerate(dots):
    d.ellipse((x0 + 20 + i * 20, y0 + 16, x0 + 32 + i * 20, y0 + 28), fill=c)
mono = font(MONO, 19, b"Regular")
y = y0 + 44
for kind, line in rows:
    if kind == "del":
        d.rectangle((x0 + 2, y, x1 - 2, y + row_h), fill=(64, 26, 30))
        color = (255, 150, 150)
    elif kind == "add":
        d.rectangle((x0 + 2, y, x1 - 2, y + row_h), fill=(22, 58, 36))
        color = (150, 230, 175)
    elif kind == "hunk":
        d.rectangle((x0 + 2, y, x1 - 2, y + row_h), fill=(28, 40, 64))
        color = (140, 170, 230)
    else:
        color = (190, 190, 200)
    d.text((x0 + 22, y + row_h / 2), line, font=mono, fill=color, anchor="lm")
    y += row_h

img.save(out, optimize=True)
print(out, img.size)
