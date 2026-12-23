"""Build every app icon from app/src-tauri/icons/source (needs Pillow, numpy, scipy).

  python scripts/make-icons.py            then: cd app && npx tauri icon src-tauri/icons/icon.png
                                          then delete icons/ios and run this script again (tauri overwrites
                                          the Android files)

full.jpg          the finished icon, square corners
symbol-green.jpg  the same symbol on #00FF00: gives the cut-out
silhouette.jpg    white on black: checked against the hand-drawn vector in drawable/ic_launcher_monochrome.xml
"""
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw
from scipy import ndimage

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / 'app/src-tauri/icons'
RES = ROOT / 'app/src-tauri/gen/android/app/src/main/res'
load = lambda n: np.asarray(Image.open(ICONS / 'source' / n).convert('RGB')).astype(float)
DENSITY = {'mdpi': 1, 'hdpi': 1.5, 'xhdpi': 2, 'xxhdpi': 3, 'xxxhdpi': 4}

# Cut-out: how much greener than its other channels a pixel is. The colours come from the
# finished icon, so no green can bleed into the edges.
g = load('symbol-green.jpg')
excess = g[..., 1] - np.maximum(g[..., 0], g[..., 2])
alpha = np.clip(1 - (excess - 25) / 190, 0, 1)
lab, n = ndimage.label(alpha > .5)
main = lab == 1 + np.argmax(ndimage.sum(alpha > .5, lab, range(1, n + 1)))
alpha *= ndimage.binary_dilation(main, iterations=3)          # drop JPEG specks
alpha[ndimage.binary_erosion(ndimage.binary_fill_holes(main), iterations=4)] = 1
art = load('full.jpg')
symbol = Image.fromarray(np.dstack([art, alpha * 255]).round().astype('uint8'), 'RGBA')

# Android shows the middle 72 of 108 dp and guarantees only a circle 66 dp wide.
ys, xs = np.nonzero(alpha > .5)
cx, cy = (xs.min() + xs.max()) / 2, (ys.min() + ys.max()) / 2
radius = np.hypot(xs - cx, ys - cy).max()
SCALE = min(1.0, 32.5 / 108 * 1024 / radius)
print(f'centre {cx:.0f},{cy:.0f}  reach {radius:.0f}px  scale {SCALE:.3f}  symbol {(xs.max()-xs.min())*SCALE/1024*108:.1f} dp wide')


def foreground(px):
    s = SCALE * px / 1024
    # Resize with premultiplied alpha so the edge keeps its own colour.
    a = np.asarray(symbol).astype(float)
    a[..., :3] *= a[..., 3:] / 255
    m = Image.fromarray(a.round().astype('uint8'), 'RGBA')
    big = m.transform((px * 2, px * 2), Image.AFFINE, (1 / s / 2, 0, cx - px / 2 / s, 0, 1 / s / 2, cy - px / 2 / s), Image.BICUBIC) if px > 512 else None
    out = big.resize((px, px), Image.LANCZOS) if big else None
    if out is None:
        w = round(1024 * s)
        small = m.resize((w, w), Image.LANCZOS)
        out = Image.new('RGBA', (px, px))
        out.paste(small, (round(px / 2 - cx * s), round(px / 2 - cy * s)))
    o = np.asarray(out).astype(float)
    k = o[..., 3:] / 255
    o[..., :3] = np.where(k > 0, o[..., :3] / np.maximum(k, 1e-3), 0).clip(0, 255)
    return Image.fromarray(o.round().astype('uint8'), 'RGBA')


def background(px):
    """The art's glow without the wallet: orange on the left, violet on the right, on #07070A."""
    y, x = np.mgrid[0:px, 0:px] / px
    glow = lambda gx, gy, r: np.exp(-(((x - gx) ** 2 + (y - gy) ** 2) / r ** 2))[..., None]
    c = np.array([7, 7, 10.]) + glow(.34, .50, .19) * [150, 58, 16] + glow(.70, .52, .19) * [66, 40, 150] + glow(.5, .30, .11) * [70, 28, 8]
    c += np.random.default_rng(1).uniform(-.5, .5, c.shape)      # no banding
    return Image.fromarray(c.clip(0, 255).round().astype('uint8'), 'RGB')


def composed(px):
    b = background(432 * 4 // 2).convert('RGBA')
    b.alpha_composite(foreground(b.width))
    m = round(b.width * 18 / 108)
    return b.crop((m, m, b.width - m, b.width - m)).resize((px, px), Image.LANCZOS)


def masked(img, radius_share):
    n = img.width * 4
    k = Image.new('L', (n, n))
    ImageDraw.Draw(k).rounded_rectangle((0, 0, n - 1, n - 1), n * radius_share, fill=255)
    img = img.copy()
    img.putalpha(k.resize(img.size, Image.LANCZOS))
    return img


for d, k in DENSITY.items():
    out = RES / f'mipmap-{d}'
    foreground(round(108 * k)).save(out / 'ic_launcher_foreground.png', optimize=True)
    background(round(108 * k)).save(out / 'ic_launcher_background.png', optimize=True)
    masked(composed(round(48 * k)), .22).save(out / 'ic_launcher.png', optimize=True)
    masked(composed(round(48 * k)), .5).save(out / 'ic_launcher_round.png', optimize=True)

# Splash: 288 dp canvas, symbol inside the middle 192 dp circle, the same 2:3 as the launcher.
(RES / 'drawable-nodpi').mkdir(exist_ok=True)
foreground(1152).save(RES / 'drawable-nodpi/splash_icon.webp', quality=92, method=6)
# In the app (lock and welcome screens), and the source for the desktop sizes.
masked(composed(288), .24).save(ROOT / 'app/src/assets/app-icon.webp', quality=92, method=6)
masked(composed(1024), .22).save(ICONS / 'icon.png', optimize=True)
