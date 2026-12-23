# Draws assets/icon.ico (all the sizes Windows uses) with Pillow.
# Usage: python assets/make_icon.py assets/icon.ico preview-256.png preview-sheet.png
import sys
from PIL import Image, ImageDraw

S = 1024  # draw large, then scale down

def rr(d, box, r, fill):
    d.rounded_rectangle(box, radius=r, fill=fill)

def draw(detail):
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # Folder back with tab
    rr(d, (64, 170, 470, 330), 56, (214, 150, 28, 255))
    rr(d, (64, 230, 960, 860), 72, (224, 160, 34, 255))
    # Folder front (slightly lighter, gradient top->bottom)
    front = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    fd = ImageDraw.Draw(front)
    top, bottom = 330, 900
    for y in range(top, bottom):
        t = (y - top) / (bottom - top)
        c = (int(255 - 10 * t), int(206 - 30 * t), int(72 - 30 * t), 255)
        fd.line([(0, y), (S, y)], fill=c)
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle((40, top, 984, bottom), radius=80, fill=255)
    img.paste(front, (0, 0), mask)
    d = ImageDraw.Draw(img)
    # Explorer window card on the folder front: a split view
    card = (220, 430, 804, 820)
    d.rounded_rectangle((card[0] + 10, card[1] + 16, card[2] + 10, card[3] + 16), radius=44, fill=(150, 95, 10, 90))
    rr(d, card, 44, (255, 255, 255, 255))
    # Title bar
    d.rounded_rectangle((card[0], card[1], card[2], card[1] + 88), radius=44, fill=(42, 98, 180, 255))
    d.rectangle((card[0], card[1] + 44, card[2], card[1] + 88), fill=(42, 98, 180, 255))
    split = card[0] + (200 if detail else 230)
    # Left pane (tree)
    d.rectangle((card[0] + 28, card[1] + 118, split - 20, card[3] - 30), fill=(222, 233, 248, 255))
    if detail:
        for i, indent in enumerate([0, 30, 30, 60, 30]):
            y = card[1] + 146 + i * 46
            d.rounded_rectangle((card[0] + 48 + indent, y, split - 44, y + 22), radius=11, fill=(42, 98, 180, 255))
    # Splitter
    d.rectangle((split - 6, card[1] + 118, split + 6, card[3] - 30), fill=(170, 178, 190, 255))
    # Right pane (contents)
    if detail:
        for i in range(5):
            y = card[1] + 146 + i * 46
            d.rounded_rectangle((split + 28, y, split + 60, y + 26), radius=6, fill=(244, 180, 40, 255))
            d.rounded_rectangle((split + 78, y + 2, card[2] - 40 - (i % 3) * 50, y + 22), radius=10, fill=(120, 130, 145, 255))
    else:
        for i in range(3):
            y = card[1] + 150 + i * 70
            d.rounded_rectangle((split + 30, y, card[2] - 40, y + 34), radius=14, fill=(120, 130, 145, 255))
    return img

big = draw(True)
small = draw(False)
sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
frames = [(small if s <= 32 else big).resize((s, s), Image.LANCZOS) for s in sizes]
out = sys.argv[1]
frames[-1].save(out, format="ICO", sizes=[(s, s) for s in sizes], append_images=frames[:-1])
big.resize((256, 256), Image.LANCZOS).save(sys.argv[2])
# Preview sheet of every size on light and dark backgrounds
sheet = Image.new("RGBA", (sum(sizes) + 20 * len(sizes) + 20, 2 * 276), (243, 243, 243, 255))
dark = Image.new("RGBA", (sheet.width, 276), (32, 32, 32, 255))
sheet.paste(dark, (0, 276))
x = 20
for s, f in zip(sizes, frames):
    for row in (0, 276):
        sheet.alpha_composite(f, (x, row + 138 - s // 2))
    x += s + 20
sheet.save(sys.argv[3])
