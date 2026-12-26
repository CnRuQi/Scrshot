"""Scrshot 应用图标生成器（纯矢量几何自绘，无外部素材）。

设计语言：Miuix / HyperOS 风格 —— 大圆角、高饱和天蓝渐变、纯白几何字形、留白克制。
主体是几何化的 "S" 字（Scrshot 首字母）+ 右上角四角星芒（截屏的"闪光"），
在所有尺寸（16~256）下都保持高对比、可辨识。

运行：python generate_icon.py
输出：resources/app_icon_256.png, resources/app.ico (多尺寸 ico 阵列),
      resources/app_icon.svg (矢量源文件)
"""

import os
import math

from PIL import Image, ImageDraw, ImageFilter

SIZE_256 = 256
ICO_SIZES = [16, 20, 24, 32, 48, 64, 128, 256]


def create_scrshot_icon(size: int = 256) -> Image.Image:
    """按超采样 4x 绘制后 LANCZOS 缩小，得到边缘干净的圆角图标。"""
    scale = 4
    S = size * scale

    # 1) 底板：上浅下深的天空蓝渐变（左上带柔光）
    grad = Image.new("RGBA", (S, S))
    px = grad.load()
    for y in range(S):
        t = y / max(1, S - 1)
        # #4A94FF -> #1A54D6
        r = round(74 + (26 - 74) * t)
        g = round(148 + (84 - 148) * t)
        b = round(255 + (214 - 255) * t)
        row = (r, g, b, 255)
        for x in range(S):
            px[x, y] = row

    margin = round(S * 0.035)
    radius = round(S * 0.235)
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle([margin, margin, S - margin, S - margin], radius=radius, fill=255)
    img = grad.convert("RGBA")
    img.putalpha(mask)

    # 2) 左上柔光（被圆角 mask 裁剪）
    sheen = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    ImageDraw.Draw(sheen).ellipse(
        [-S * 0.20, -S * 0.50, S * 0.80, S * 0.52], fill=(255, 255, 255, 38)
    )
    sheen.putalpha(Image.composite(sheen.getchannel("A"), Image.new("L", (S, S), 0), mask))
    img = Image.alpha_composite(img, sheen)
    d = ImageDraw.Draw(img)

    # 3) 内描边高光
    d.rounded_rectangle(
        [margin + 2, margin + 2, S - margin - 2, S - margin - 2],
        radius=radius,
        outline=(255, 255, 255, 110),
        width=max(2, round(S * 0.005)),
    )

    # 4) 几何化 S：粗白色圆头折线（块面感，16px 仍然清晰）
    w = round(S * 0.070)
    x1, x2 = round(S * 0.335), round(S * 0.665)
    y1, ym, y2 = round(S * 0.330), round(S * 0.510), round(S * 0.690)
    r = w // 2

    def round_line(p1, p2):
        d.line([p1, p2], fill=(255, 255, 255, 255), width=w)
        for p in (p1, p2):
            d.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], fill=(255, 255, 255, 255))

    round_line((x1, y1), (x2, y1))
    round_line((x1, y1), (x1, ym))
    round_line((x1, ym), (x2, ym))
    round_line((x2, ym), (x2, y2))
    round_line((x2, y2), (x1, y2))

    # 5) 右上角四角星芒（截屏的闪光意象）
    cx, cy = round(S * 0.79), round(S * 0.24)
    outer, inner = round(S * 0.085), round(S * 0.027)
    star = [
        (cx, cy - outer), (cx + inner, cy - inner), (cx + outer, cy), (cx + inner, cy + inner),
        (cx, cy + outer), (cx - inner, cy + inner), (cx - outer, cy), (cx - inner, cy - inner),
    ]
    d.polygon(star, fill=(255, 255, 255, 255))

    return img.resize((size, size), Image.LANCZOS)


def write_svg(path: str) -> None:
    """写出同一几何图形的矢量源文件（viewBox 1024）。"""
    svg = '''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#4A94FF"/>
      <stop offset="1" stop-color="#1A54D6"/>
    </linearGradient>
    <radialGradient id="glow" cx="30%" cy="0%" r="80%">
      <stop offset="0" stop-color="#FFFFFF" stop-opacity="0.30"/>
      <stop offset="1" stop-color="#FFFFFF" stop-opacity="0"/>
    </radialGradient>
    <clipPath id="clip"><rect x="36" y="36" width="952" height="952" rx="240"/></clipPath>
  </defs>
  <rect x="36" y="36" width="952" height="952" rx="240" fill="url(#bg)"/>
  <rect x="36" y="36" width="952" height="952" rx="240" fill="url(#glow)" clip-path="url(#clip)"/>
  <rect x="38" y="38" width="948" height="948" rx="238" fill="none" stroke="#FFFFFF" stroke-opacity="0.43" stroke-width="6"/>
  <path d="M681 338 H343 V522 H681 V706 H343" fill="none" stroke="#FFFFFF" stroke-width="72"
        stroke-linecap="round" stroke-linejoin="round"/>
  <polygon points="809,159 836,218 896,245 836,272 809,331 782,272 722,245 782,218" fill="#FFFFFF"/>
</svg>
'''
    with open(path, "w", encoding="utf-8") as f:
        f.write(svg)


if __name__ == "__main__":
    os.makedirs("resources", exist_ok=True)

    icon_256 = create_scrshot_icon(SIZE_256)
    icon_256.save("resources/app_icon_256.png", "PNG")
    print("Saved resources/app_icon_256.png (Scrshot Miuix-style icon)")

    ico_images = [create_scrshot_icon(sz) for sz in ICO_SIZES]
    icon_256.save("resources/app.ico", format="ICO", sizes=[(s, s) for s in ICO_SIZES])
    print(f"Saved resources/app.ico with multiple sizes {ICO_SIZES}")

    write_svg("resources/app_icon.svg")
    print("Saved resources/app_icon.svg")
