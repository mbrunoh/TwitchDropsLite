"""Ícone desenhado em código. `python icon.py saida.ico` gera o .ico do build."""
from __future__ import annotations

import sys

from PIL import Image, ImageDraw

ACCENT_A = (124, 108, 255)   # índigo
ACCENT_B = (56, 189, 248)    # azul-céu
GREY_A = (90, 96, 112)
GREY_B = (60, 64, 76)


def make_icon(size: int = 64, active: bool = True) -> Image.Image:
    s = 4
    W = size * s
    a, b = (ACCENT_A, ACCENT_B) if active else (GREY_A, GREY_B)
    # gradiente diagonal
    grad = Image.new("RGBA", (W, W))
    px = grad.load()
    for y in range(W):
        for x in range(W):
            t = (x + y) / (2 * W)
            px[x, y] = (int(a[0] + (b[0] - a[0]) * t), int(a[1] + (b[1] - a[1]) * t),
                        int(a[2] + (b[2] - a[2]) * t), 255)
    mask = Image.new("L", (W, W), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, W - 1, W - 1], radius=int(W * 0.26), fill=255)
    img = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    img.paste(grad, (0, 0), mask)
    d = ImageDraw.Draw(img)
    # "play" arredondado
    cx, cy, r = W * 0.53, W * 0.5, W * 0.24
    tri = [(cx - r * 0.75, cy - r), (cx - r * 0.75, cy + r), (cx + r, cy)]
    d.polygon(tri, fill="white")
    # pequena moeda
    cr = W * 0.11
    ox, oy = W * 0.74, W * 0.74
    d.ellipse([ox - cr, oy - cr, ox + cr, oy + cr], fill=(255, 214, 102), outline="white", width=max(2, W // 64))
    return img.resize((size, size), Image.LANCZOS)


def save_ico(path: str) -> None:
    make_icon(256).save(path, sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "icon.ico"
    save_ico(out)
    print("ícone salvo em", out)
