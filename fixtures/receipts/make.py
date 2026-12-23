"""Synthetic Philippine receipts for the M7 tests and the receipt bake-off (PLAN §9A.3).

Writes, for each receipt:
  <name>.png        the receipt as a phone photo might show it (thermal-print look, slight tilt)
  <name>.rows.txt   the printed lines, one per row (what a perfect OCR would give)
  <name>.ocr.txt    the lines with typical OCR misreads (O/0, S/5, a lost decimal point), for
                    receipts where a misread is part of the test; otherwise a copy of rows
and expected.json with every receipt's true figures (integer centavos).

All of them are made up: the footer says SAMPLE, the TINs and numbers are invented.
Run from anywhere: python fixtures/receipts/make.py   (needs Pillow; uses Windows' Consolas)
"""
import json
import math
import os
import random

from PIL import Image, ImageDraw, ImageFilter, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
FONT = "C:/Windows/Fonts/consola.ttf"
WIDTH = 40  # characters per printed line


def peso(c):
    return f"{c // 100:,}.{c % 100:02d}"


def lr(left, right):
    gap = max(1, WIDTH - len(left) - len(right))
    return left + " " * gap + right


def centre(s):
    return s.center(WIDTH).rstrip()


class R:
    def __init__(self, name):
        self.name = name
        self.lines = []
        self.exp = {"items": [], "discount": 0}
        self.misreads = []  # (row index, wrong text)

    def head(self, merchant, *more):
        self.exp["merchant"] = merchant
        self.lines.append(centre(merchant))
        for m in more:
            self.lines.append(centre(m))

    def add(self, s):
        self.lines.append(s)

    def item(self, name, amount, qty=1, unit=None):
        self.exp["items"].append({"name": name, "qty": qty, "amount": amount})
        if qty > 1:
            self.lines.append(lr(f"{name} {qty} @ {peso(unit)}", peso(amount)))
        else:
            self.lines.append(lr(name, peso(amount)))

    def money(self, key, label, amount):
        self.exp[key] = amount
        self.lines.append(lr(label, peso(amount)))

    def misread(self, wrong):
        """The last line, as OCR misreads it."""
        self.misreads.append((len(self.lines) - 1, wrong))


def vat_split(vatable_incl):
    """VAT-inclusive sales → (VATable base, VAT), VAT = base × 12%, base = incl / 1.12."""
    base = (vatable_incl * 100 + 56) // 112
    return base, vatable_incl - base


def receipts():
    out = []

    # 1. Supermarket: VATable and VAT-exempt goods, cash and change.
    r = R("supermarket")
    r.head("PUREGOLD PRICE CLUB", "AURORA BLVD CUBAO QC", "VAT REG TIN 000-111-222-00001")
    r.add("SI No. 0045127")
    r.add("12/18/2026 18:42  POS 03")
    goods = [("RICE DINORADO 5KG", 32500, 1, None, False), ("EGGS LARGE 12S", 9600, 1, None, True),
             ("BEAR BRAND 320G", 8250, 1, None, True), ("SARDINES 155G", 6600, 3, 2200, True),
             ("PANCIT CANTON", 7200, 4, 1800, True), ("SAYOTE", 2800, 1, None, False),
             ("DISHWASHING 250ML", 4675, 1, None, True), ("COFFEE 3IN1 10S", 13800, 1, None, True)]
    for n, a, q, u, _ in goods:
        r.item(n, a, q, u)
    total = sum(g[1] for g in goods)
    r.money("total", "TOTAL", total)
    r.misread(lr("TOTAL", peso(total).replace(".", "")))  # the decimal point lost
    r.money("cash", "CASH", 100000)
    r.money("change", "CHANGE", 100000 - total)
    incl = sum(g[1] for g in goods if g[4])
    base, vat = vat_split(incl)
    r.money("vatable", "VATable Sales", base)
    r.money("vat", "VAT Amount", vat)
    r.money("vat_exempt", "VAT-Exempt Sales", total - incl)
    r.exp["date"] = "2026-12-18"
    out.append(r)

    # 2. Fast food: qty lines, VAT, GCash.
    r = R("fastfood")
    r.head("JOLLIBEE KATIPUNAN", "KATIPUNAN AVE QC", "VAT REG TIN 000-333-444-00012")
    r.add("OR No. 00098812")
    r.add("12/17/2026 12:15")
    for n, a, q, u in [("CHICKENJOY 1PC", 19800, 2, 9900), ("JOLLY SPAGHETTI", 7000, 1, None),
                       ("YUMBURGER", 4500, 1, None), ("COKE MISMO", 3000, 2, 1500)]:
        r.item(n, a, q, u)
    total = 19800 + 7000 + 4500 + 3000
    r.money("total", "TOTAL", total)
    r.add(lr("GCASH", peso(total)))
    base, vat = vat_split(total)
    r.money("vatable", "VATable Sales", base)
    r.misread(lr("VATab1e Sa1es", peso(base).replace("0", "O", 1)))  # O for 0
    r.money("vat", "VAT Amount", vat)
    r.exp["date"] = "2026-12-17"
    out.append(r)

    # 3. Fuel: liters and price per liter on the item line.
    r = R("fuel")
    r.head("PETRON KATIPUNAN", "KATIPUNAN AVE COR B GONZALES", "VAT REG TIN 000-555-666-00003")
    r.add("SI No. 0331876")
    r.add("12/16/2026 07:58  PUMP 4")
    price, ml = 6145, 3254  # ₱61.45/L, 3.254 L for a ₱200 preset
    amount = 20000
    r.exp["items"].append({"name": "XTRA ADVANCE", "qty": 1, "amount": amount})
    r.add(lr(f"XTRA ADVANCE {ml / 1000:.3f}L @ {peso(price)}", peso(amount)))
    r.exp["fuel"] = {"milliliters": ml, "price_per_liter": price}
    r.money("total", "TOTAL", amount)
    r.money("cash", "CASH", 20000)
    r.money("change", "CHANGE", 0)
    base, vat = vat_split(amount)
    r.money("vatable", "VATable Sales", base)
    r.money("vat", "VAT Amount", vat)
    r.exp["date"] = "2026-12-16"
    out.append(r)

    # 4. Pharmacy: medicine (VAT-exempt by law for some), Maya payment.
    r = R("pharmacy")
    r.head("MERCURY DRUG", "MARIKINA HEIGHTS", "VAT REG TIN 000-777-888-00104")
    r.add("SI No. 1120034")
    r.add("12/15/2026 20:05")
    items = [("BIOGESIC 500MG 10S", 5500, 1, None, True), ("NEOZEP FORTE 10S", 6200, 1, None, True),
             ("METFORMIN 500MG 30S", 21000, 1, None, False), ("ALCOHOL 70% 250ML", 7800, 1, None, True)]
    for n, a, q, u, _ in items:
        r.item(n, a, q, u)
    total = sum(i[1] for i in items)
    r.money("total", "TOTAL", total)
    r.misread(lr("T0TAL", peso(total).replace("5", "S")))
    r.add(lr("MAYA", peso(total)))
    incl = sum(i[1] for i in items if i[4])
    base, vat = vat_split(incl)
    r.money("vatable", "VATable Sales", base)
    r.money("vat", "VAT Amount", vat)
    r.money("vat_exempt", "VAT-Exempt Sales", total - incl)
    r.exp["date"] = "2026-12-15"
    out.append(r)

    # 5. Senior citizen discount at a restaurant: VAT removed, then 20% off the VAT-exclusive price.
    r = R("senior")
    r.head("MAX'S RESTAURANT", "MAGINHAWA ST QC", "VAT REG TIN 000-999-000-00021")
    r.add("OR No. 0007731")
    r.add("12/14/2026 13:30")
    for n, a in [("FRIED CHICKEN WHOLE", 62000), ("PANCIT CANTON PLATTER", 34000), ("SINIGANG NA BABOY", 16000)]:
        r.item(n, a)
    gross = 62000 + 34000 + 16000
    r.money("subtotal", "SUBTOTAL", gross)
    base, vat = vat_split(gross)
    r.add(lr("LESS: VAT 12%", peso(vat)))
    sc = (base * 20 + 50) // 100
    r.add(lr("LESS: SC DISC 20%", peso(sc)))
    r.exp["discount"] = vat + sc
    r.money("total", "TOTAL AMOUNT DUE", gross - vat - sc)
    r.money("cash", "CASH", 100000)
    r.money("change", "CHANGE", 100000 - (gross - vat - sc))
    r.money("vat_exempt", "VAT-Exempt Sales", base)
    r.add("SC ID: 0451-22  NAME: J DELA CRUZ")
    r.exp["date"] = "2026-12-14"
    out.append(r)

    # 6. Non-VAT bakery: everything VAT-exempt, no VAT block.
    r = R("nonvat")
    r.head("ANNIE'S BAKESHOP", "NON-VAT REG TIN 000-121-343-00000", "MARIKINA CITY")
    r.add("OR No. 004512")
    r.add("12/18/2026 06:40")
    for n, a, q, u in [("PANDESAL", 5000, 20, 250), ("ENSAYMADA", 3000, 2, 1500), ("SPANISH BREAD", 2400, 4, 600)]:
        r.item(n, a, q, u)
    total = 5000 + 3000 + 2400
    r.money("total", "TOTAL", total)
    r.money("cash", "CASH", 20000)
    r.money("change", "CHANGE", 20000 - total)
    r.misread(lr("CHANGE", peso(20000 - total).replace("9", "8")))  # 8 for 9
    r.money("vat_exempt", "VAT-Exempt Sales", total)
    r.exp["date"] = "2026-12-18"
    out.append(r)

    for r in out:
        r.add("")
        r.add(centre("THANK YOU! COME AGAIN"))
        r.add(centre("** SAMPLE - NOT A REAL RECEIPT **"))
    return out


def render(lines, path, seed):
    rnd = random.Random(seed)
    font = ImageFont.truetype(FONT, 22)
    cw = font.getbbox("M")[2]
    lh = 30
    w, h = cw * WIDTH + 80, lh * len(lines) + 120
    paper = Image.new("L", (w, h), 246)
    d = ImageDraw.Draw(paper)
    for i, line in enumerate(lines):
        ink = rnd.randint(20, 70)  # thermal print fades a little line to line
        d.text((40, 60 + i * lh), line, font=font, fill=ink)
    # Paper texture, a slight blur and a small tilt, on a darker table.
    noise = Image.effect_noise((w, h), 10).point(lambda v: v // 8)
    paper = Image.blend(paper, noise.convert("L"), 0.04).filter(ImageFilter.GaussianBlur(0.6))
    angle = rnd.uniform(-2.0, 2.0)
    canvas = Image.new("L", (w + 120, h + 120), 70)
    canvas.paste(paper, (60, 60))
    canvas = canvas.rotate(angle, resample=Image.BICUBIC, fillcolor=70)
    canvas.convert("RGB").save(path, optimize=True)


def main():
    expected = {}
    for i, r in enumerate(receipts()):
        rows = [l for l in r.lines if l.strip()]
        ocr = list(r.lines)
        for idx, wrong in r.misreads:
            ocr[idx] = wrong
        ocr = [l for l in ocr if l.strip()]
        render(r.lines, os.path.join(HERE, f"{r.name}.png"), seed=i)
        with open(os.path.join(HERE, f"{r.name}.rows.txt"), "w", encoding="utf-8", newline="\n") as f:
            f.write("\n".join(" ".join(l.split()) for l in rows) + "\n")
        with open(os.path.join(HERE, f"{r.name}.ocr.txt"), "w", encoding="utf-8", newline="\n") as f:
            f.write("\n".join(" ".join(l.split()) for l in ocr) + "\n")
        r.exp["misread_rows"] = [rows.index(r.lines[idx]) for idx, _ in r.misreads]
        expected[r.name] = r.exp
    with open(os.path.join(HERE, "expected.json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(expected, f, indent=1, ensure_ascii=False)
        f.write("\n")
    print("wrote", len(expected), "receipts to", HERE)


if __name__ == "__main__":
    main()
