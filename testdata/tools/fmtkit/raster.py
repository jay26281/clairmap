"""fmtkit.raster：纯 Python 光栅绘制与图片编码器（只用标准库）。

用途
----
1. 作为 fmtkit.images 的"纯 Python 回退"后端：在没有 PowerShell/GDI+ 的环境（如 Linux）
   里解释同一份"绘制指令"（spec），画到 RGB 画布上。
2. 提供独立的图片编码器：PNG、BMP、GIF、TIFF、JPEG、WebP（VP8L 无损）。
   Windows 主路径下 GDI+ 不能输出 WebP，此时 images 模块先让 GDI+ 输出 BMP，
   再用这里的 decode_bmp + encode_webp 转码。

主要对象
--------
Canvas(width, height, bg)       RGB 画布（bytearray，行优先，每像素 3 字节）
render_spec(spec, aa=False)     解释 images 模块生成的绘制指令，返回 (Canvas, stats)
encode(canvas, fmt, quality=90, subsampling="420")   编码为 png/jpeg/bmp/gif/tiff/webp 字节
encode_png / encode_bmp / encode_gif / encode_tiff / encode_jpeg / encode_webp
decode_bmp(data)                解码 24/32 位无压缩 BMP（GDI+ 输出）为 Canvas
text_width(text, font, size)    文字宽度估算（布局用，与两个后端一致）

内置位图字体
------------
5×7 点阵（含 2 行下伸部，共 9 行），覆盖完整 ASCII 可打印字符（0x20–0x7E）以及少量常用符号
（● • · — – … ° × ¥ ✓ ✗ → ← ↑ ↓ ▲ ▼ ■ □ ★ ☆ © ± µ）。任意字号按浮点比例放大。
CJK（中日韩）等其他字符无法用标准库渲染，绘制为"占位方块"（带由码位决定的内部花纹，
不同汉字看起来不同），并在 stats 中计数，images 模块据此在 meta 里标注 cjk_rendered=False。
"""
from __future__ import annotations

import math
import struct
import unicodedata
import zlib
from operator import mul
from typing import Iterable, Optional, Sequence

__all__ = [
    "Canvas", "render_spec", "encode", "encode_png", "encode_bmp", "encode_gif", "encode_tiff",
    "encode_jpeg", "encode_webp", "decode_bmp", "packbits", "tiff_lzw", "text_width", "char_advance", "font_class",
    "GLYPHS", "lcg_noise_points", "FORMATS",
]

FORMATS = ("png", "jpeg", "bmp", "gif", "tiff", "webp")

# ---------------------------------------------------------------------------
# 位图字体：每行 5 列，'#' 为点亮；每个字形 7~9 行（第 8、9 行为下伸部）。
# 行格式：<字符> <行1> <行2> ...
# ---------------------------------------------------------------------------
_FONT_SRC = r"""
  ..... ..... ..... ..... ..... ..... .....
! ..#.. ..#.. ..#.. ..#.. ..#.. ..... ..#..
" .#.#. .#.#. ..... ..... ..... ..... .....
# .#.#. .#.#. ##### .#.#. ##### .#.#. .#.#.
$ ..#.. .#### #.#.. .###. ..#.# ####. ..#..
% ##... ##..# ...#. ..#.. .#... #..## ...##
& .##.. #..#. #.#.. .#... #.#.# #..#. .##.#
' ..#.. ..#.. ..... ..... ..... ..... .....
( ...#. ..#.. .#... .#... .#... ..#.. ...#.
) .#... ..#.. ...#. ...#. ...#. ..#.. .#...
* ..... ..#.. #.#.# .###. #.#.# ..#.. .....
+ ..... ..#.. ..#.. ##### ..#.. ..#.. .....
, ..... ..... ..... ..... ..... .##.. ..#.. .#...
- ..... ..... ..... ##### ..... ..... .....
. ..... ..... ..... ..... ..... .##.. .##..
/ ..... ....# ...#. ..#.. .#... #.... .....
0 .###. #...# #..## #.#.# ##..# #...# .###.
1 ..#.. .##.. ..#.. ..#.. ..#.. ..#.. .###.
2 .###. #...# ....# ...#. ..#.. .#... #####
3 ##### ...#. ..#.. ...#. ....# #...# .###.
4 ...#. ..##. .#.#. #..#. ##### ...#. ...#.
5 ##### #.... ####. ....# ....# #...# .###.
6 ..##. .#... #.... ####. #...# #...# .###.
7 ##### ....# ...#. ..#.. .#... .#... .#...
8 .###. #...# #...# .###. #...# #...# .###.
9 .###. #...# #...# .#### ....# ...#. .##..
: ..... .##.. .##.. ..... .##.. .##.. .....
; ..... .##.. .##.. ..... .##.. .##.. ..#.. .#...
< ...#. ..#.. .#... #.... .#... ..#.. ...#.
= ..... ..... ##### ..... ##### ..... .....
> .#... ..#.. ...#. ....# ...#. ..#.. .#...
? .###. #...# ....# ...#. ..#.. ..... ..#..
@ .###. #...# ....# .##.# #.#.# #.#.# .###.
A .###. #...# #...# ##### #...# #...# #...#
B ####. #...# #...# ####. #...# #...# ####.
C .###. #...# #.... #.... #.... #...# .###.
D ###.. #..#. #...# #...# #...# #..#. ###..
E ##### #.... #.... ####. #.... #.... #####
F ##### #.... #.... ####. #.... #.... #....
G .###. #...# #.... #.### #...# #...# .####
H #...# #...# #...# ##### #...# #...# #...#
I .###. ..#.. ..#.. ..#.. ..#.. ..#.. .###.
J ..### ...#. ...#. ...#. ...#. #..#. .##..
K #...# #..#. #.#.. ##... #.#.. #..#. #...#
L #.... #.... #.... #.... #.... #.... #####
M #...# ##.## #.#.# #.#.# #...# #...# #...#
N #...# #...# ##..# #.#.# #..## #...# #...#
O .###. #...# #...# #...# #...# #...# .###.
P ####. #...# #...# ####. #.... #.... #....
Q .###. #...# #...# #...# #.#.# #..#. .##.#
R ####. #...# #...# ####. #.#.. #..#. #...#
S .#### #.... #.... .###. ....# ....# ####.
T ##### ..#.. ..#.. ..#.. ..#.. ..#.. ..#..
U #...# #...# #...# #...# #...# #...# .###.
V #...# #...# #...# #...# #...# .#.#. ..#..
W #...# #...# #...# #.#.# #.#.# #.#.# .#.#.
X #...# #...# .#.#. ..#.. .#.#. #...# #...#
Y #...# #...# .#.#. ..#.. ..#.. ..#.. ..#..
Z ##### ....# ...#. ..#.. .#... #.... #####
[ .###. .#... .#... .#... .#... .#... .###.
\ ..... #.... .#... ..#.. ...#. ....# .....
] .###. ...#. ...#. ...#. ...#. ...#. .###.
^ ..#.. .#.#. #...# ..... ..... ..... .....
_ ..... ..... ..... ..... ..... ..... ..... #####
` .#... ..#.. ..... ..... ..... ..... .....
a ..... ..... .###. ....# .#### #...# .####
b #.... #.... #.##. ##..# #...# #...# ####.
c ..... ..... .###. #.... #.... #...# .###.
d ....# ....# .##.# #..## #...# #...# .####
e ..... ..... .###. #...# ##### #.... .###.
f ..##. .#..# .#... ###.. .#... .#... .#...
g ..... ..... .#### #...# #...# .#### ....# #...# .###.
h #.... #.... #.##. ##..# #...# #...# #...#
i ..#.. ..... .##.. ..#.. ..#.. ..#.. .###.
j ...#. ..... ..##. ...#. ...#. ...#. ...#. #..#. .##..
k #.... #.... #..#. #.#.. ##... #.#.. #..#.
l .##.. ..#.. ..#.. ..#.. ..#.. ..#.. .###.
m ..... ..... ##.#. #.#.# #.#.# #.#.# #.#.#
n ..... ..... #.##. ##..# #...# #...# #...#
o ..... ..... .###. #...# #...# #...# .###.
p ..... ..... ####. #...# #...# ####. #.... #.... #....
q ..... ..... .#### #...# #...# .#### ....# ....# ....#
r ..... ..... #.##. ##..# #.... #.... #....
s ..... ..... .###. #.... .###. ....# ####.
t .#... .#... ###.. .#... .#... .#..# ..##.
u ..... ..... #...# #...# #...# #..## .##.#
v ..... ..... #...# #...# #...# .#.#. ..#..
w ..... ..... #...# #...# #.#.# #.#.# .#.#.
x ..... ..... #...# .#.#. ..#.. .#.#. #...#
y ..... ..... #...# #...# #...# .#### ....# #...# .###.
z ..... ..... ##### ...#. ..#.. .#... #####
{ ...#. ..#.. ..#.. .#... ..#.. ..#.. ...#.
| ..#.. ..#.. ..#.. ..#.. ..#.. ..#.. ..#.. ..#..
} .#... ..#.. ..#.. ...#. ..#.. ..#.. .#...
~ ..... ..... .#... #.#.# ...#. ..... .....
● ..... .###. ##### ##### ##### .###. .....
• ..... ..... .###. .###. .###. ..... .....
· ..... ..... ..... ..#.. ..... ..... .....
— ..... ..... ..... ##### ..... ..... .....
– ..... ..... ..... .###. ..... ..... .....
… ..... ..... ..... ..... ..... ..... #.#.#
° .##.. #..#. .##.. ..... ..... ..... .....
× ..... #...# .#.#. ..#.. .#.#. #...# .....
¥ #...# .#.#. ..#.. ##### ..#.. ##### ..#..
✓ ..... ....# ...#. #.#.. .#... ..... .....
✗ ..... #...# .#.#. ..#.. .#.#. #...# .....
→ ..... ..#.. ...#. ##### ...#. ..#.. .....
← ..... ..#.. .#... ##### .#... ..#.. .....
↑ ..#.. .###. #.#.# ..#.. ..#.. ..#.. .....
↓ ..#.. ..#.. ..#.. #.#.# .###. ..#.. .....
▲ ..... ..#.. .###. ##### ..... ..... .....
▼ ..... ##### .###. ..#.. ..... ..... .....
■ ..... ##### ##### ##### ##### ##### .....
□ ..... ##### #...# #...# #...# ##### .....
★ ..#.. ..#.. ##### .###. .#.#. #...# .....
☆ ..#.. .#.#. #...# .#.#. .#.#. ##.## .....
© .###. #...# #.#.# ##..# #.#.# #...# .###.
± ..#.. ..#.. ##### ..#.. ..#.. ..... #####
µ ..... ..... #...# #...# #...# ##.## #.#.. #....
"""


def _parse_font(src: str) -> dict:
    glyphs = {}
    for line in src.split("\n"):
        if not line:
            continue
        ch = line[0]
        rows = line[2:].split()
        if not 7 <= len(rows) <= 9 or any(len(r) != 5 for r in rows):
            raise ValueError("bad glyph %r" % ch)
        rows = rows + ["....."] * (9 - len(rows))
        glyphs[ch] = tuple(int(r.replace("#", "1").replace(".", "0"), 2) for r in rows)
    return glyphs


GLYPHS = _parse_font(_FONT_SRC)
assert all(chr(c) in GLYPHS for c in range(0x20, 0x7F)), "ASCII 字形不完整"

# ---------------------------------------------------------------------------
# 字宽估算（两个后端共用的布局度量）
# ---------------------------------------------------------------------------
_PROP_NARROW = set(" ijlI!|.,:;'`")
_PROP_SEMI = set("frtj()[]{}\"-/\\*")
_PROP_WIDE = set("MWmw@%")


def font_class(font: str) -> str:
    """把字体名归类：mono（Consolas 等等宽西文字体）、cjkmono（SimSun/SimHei：西文半角 0.5em）、prop（微软雅黑等比例字体）。"""
    f = (font or "").lower().replace(" ", "")
    if "consolas" in f or "courier" in f or "nsimsun" in f or "新宋体" in f or "mono" in f:
        return "mono"
    if f in ("simsun", "宋体", "simhei", "黑体", "fangsong", "仿宋", "kaiti", "楷体") or "simsun" in f or "simhei" in f:
        return "cjkmono"
    return "prop"


def _is_wide(ch: str) -> bool:
    o = ord(ch)
    if o < 0x1100:
        return False
    ea = unicodedata.east_asian_width(ch)
    if ea in ("W", "F"):
        return True
    return ea == "A" and o >= 0x2000


def char_advance(ch: str, fclass: str, size: float) -> float:
    """单个字符的水平前进量（像素）。fclass 为 font_class() 的结果。"""
    o = ord(ch)
    if o < 0x80:
        if fclass == "mono":
            return 0.55 * size
        if fclass == "cjkmono":
            return 0.5 * size
        if ch in _PROP_NARROW:
            return 0.3 * size
        if ch in _PROP_SEMI:
            return 0.42 * size
        if ch in _PROP_WIDE:
            return 0.88 * size
        if "A" <= ch <= "Z" or ch == "&":
            return 0.68 * size
        return 0.58 * size
    if _is_wide(ch):
        return (1.1 if fclass == "mono" else 1.0) * size
    if fclass == "mono":
        return 0.55 * size
    if fclass == "cjkmono":
        return 0.5 * size
    return 0.6 * size


def text_width(text: str, font: str, size: float) -> float:
    """估算一行文字的像素宽度（布局用）。两个后端都按这个度量排版。"""
    fc = font_class(font)
    return sum(char_advance(ch, fc, size) for ch in text)


# ---------------------------------------------------------------------------
# 颜色与画布
# ---------------------------------------------------------------------------

def _c4(c) -> tuple:
    if c is None:
        return None
    if len(c) == 3:
        return (int(c[0]), int(c[1]), int(c[2]), 255)
    return (int(c[0]), int(c[1]), int(c[2]), int(c[3]))


def _px_range(a: float, b: float) -> tuple:
    """像素中心落在 [a, b) 内的像素下标范围（与 GDI+ PixelOffsetMode.Half 一致）。"""
    return math.ceil(a - 0.5), math.ceil(b - 0.5)


class Canvas:
    """RGB 画布。px 为 bytearray，长度 width*height*3，行优先、自上而下。"""

    def __init__(self, width: int, height: int, bg=(255, 255, 255)):
        self.width = int(width)
        self.height = int(height)
        if self.width <= 0 or self.height <= 0:
            raise ValueError("画布尺寸必须为正")
        bg = _c4(bg)
        self.px = bytearray(bytes(bg[:3]) * (self.width * self.height))
        self.aa = False

    # -- 基本像素操作 --
    def get(self, x: int, y: int) -> tuple:
        o = (y * self.width + x) * 3
        return tuple(self.px[o:o + 3])

    def set(self, x: int, y: int, c) -> None:
        if 0 <= x < self.width and 0 <= y < self.height:
            o = (y * self.width + x) * 3
            self.px[o:o + 3] = bytes(c[:3])

    def blend_px(self, x: int, y: int, c, a: int) -> None:
        if a <= 0 or not (0 <= x < self.width and 0 <= y < self.height):
            return
        o = (y * self.width + x) * 3
        p = self.px
        if a >= 255:
            p[o:o + 3] = bytes(c[:3])
            return
        ia = 255 - a
        p[o] = (c[0] * a + p[o] * ia + 127) // 255
        p[o + 1] = (c[1] * a + p[o + 1] * ia + 127) // 255
        p[o + 2] = (c[2] * a + p[o + 2] * ia + 127) // 255

    def span(self, y: int, x0: int, x1: int, c) -> None:
        """在第 y 行把 [x0, x1) 填成颜色 c（RGBA，A<255 时混合）。"""
        if y < 0 or y >= self.height:
            return
        x0 = max(0, x0)
        x1 = min(self.width, x1)
        n = x1 - x0
        if n <= 0:
            return
        a = c[3]
        o = (y * self.width + x0) * 3
        if a >= 255:
            self.px[o:o + 3 * n] = bytes(c[:3]) * n
        elif a > 0:
            p = self.px
            ia = 255 - a
            r, g, b = c[0] * a + 127, c[1] * a + 127, c[2] * a + 127
            for i in range(o, o + 3 * n, 3):
                p[i] = (r + p[i] * ia) // 255
                p[i + 1] = (g + p[i + 1] * ia) // 255
                p[i + 2] = (b + p[i + 2] * ia) // 255

    # -- 图元 --
    def fill_rect(self, x: float, y: float, w: float, h: float, c) -> None:
        c = _c4(c)
        x0, x1 = _px_range(x, x + w)
        y0, y1 = _px_range(y, y + h)
        for yy in range(max(0, y0), min(self.height, y1)):
            self.span(yy, x0, x1, c)

    def _spans_rrect(self, x, y, w, h, r):
        """圆角矩形每行的 (y, xa, xb) 浮点区间。"""
        r = max(0.0, min(float(r), w / 2.0, h / 2.0))
        y0, y1 = _px_range(y, y + h)
        out = []
        for yy in range(max(0, y0), min(self.height, y1)):
            yc = yy + 0.5
            if r > 0 and yc < y + r:
                dy = y + r - yc
            elif r > 0 and yc > y + h - r:
                dy = yc - (y + h - r)
            else:
                dy = 0.0
            if dy > 0:
                dx = math.sqrt(max(0.0, r * r - dy * dy))
                out.append((yy, x + r - dx, x + w - r + dx))
            else:
                out.append((yy, x, x + w))
        return out

    def _spans_ellipse(self, x, y, w, h):
        cx, cy, rx, ry = x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0
        y0, y1 = _px_range(y, y + h)
        out = []
        if rx <= 0 or ry <= 0:
            return out
        for yy in range(max(0, y0), min(self.height, y1)):
            t = (yy + 0.5 - cy) / ry
            if abs(t) <= 1:
                dx = rx * math.sqrt(1 - t * t)
                out.append((yy, cx - dx, cx + dx))
        return out

    def _fill_shape(self, outer, inner, fill, outline):
        inner_map = {s[0]: s for s in inner} if inner is not None else {}
        for yy, xa, xb in outer:
            a0, a1 = _px_range(xa, xb)
            if outline is None:
                if fill is not None:
                    self.span(yy, a0, a1, fill)
                continue
            ins = inner_map.get(yy)
            if ins is None:
                self.span(yy, a0, a1, outline)
                continue
            b0, b1 = _px_range(ins[1], ins[2])
            self.span(yy, a0, b0, outline)
            if fill is not None:
                self.span(yy, b0, b1, fill)
            self.span(yy, b1, a1, outline)

    def round_rect(self, x, y, w, h, r, fill=None, outline=None, width=1.0) -> None:
        fill, outline = _c4(fill), _c4(outline)
        if outline is not None and width > 0:
            # 与 GDI+ DrawPath 一致：描边以路径为中心线，内外各 width/2
            hw = width / 2.0
            outer = self._spans_rrect(x - hw, y - hw, w + width, h + width, r + hw)
            inner = self._spans_rrect(x + hw, y + hw, w - width, h - width, max(0.0, r - hw)) if w > width and h > width else []
            if fill is not None:
                for yy, xa, xb in self._spans_rrect(x, y, w, h, r):
                    a0, a1 = _px_range(xa, xb)
                    self.span(yy, a0, a1, fill)
            self._fill_shape(outer, inner, None, outline)
        elif fill is not None:
            self._fill_shape(self._spans_rrect(x, y, w, h, r), None, fill, None)

    def ellipse(self, x, y, w, h, fill=None, outline=None, width=1.0) -> None:
        fill, outline = _c4(fill), _c4(outline)
        if fill is not None:
            self._fill_shape(self._spans_ellipse(x, y, w, h), None, fill, None)
        if outline is not None and width > 0:
            hw = width / 2.0
            outer = self._spans_ellipse(x - hw, y - hw, w + width, h + width)
            inner = self._spans_ellipse(x + hw, y + hw, w - width, h - width) if w > width and h > width else []
            self._fill_shape(outer, inner, None, outline)

    def polygon(self, pts: Sequence[float], c) -> None:
        """填充多边形；pts 为扁平坐标 [x0, y0, x1, y1, ...]（奇偶规则）。"""
        c = _c4(c)
        n = len(pts) // 2
        if n < 3:
            return
        xs = [float(pts[2 * i]) for i in range(n)]
        ys = [float(pts[2 * i + 1]) for i in range(n)]
        y0, y1 = _px_range(min(ys), max(ys))
        edges = []
        for i in range(n):
            xa, ya, xb, yb = xs[i], ys[i], xs[(i + 1) % n], ys[(i + 1) % n]
            if ya == yb:
                continue
            if ya > yb:
                xa, ya, xb, yb = xb, yb, xa, ya
            edges.append((ya, yb, xa, (xb - xa) / (yb - ya)))
        for yy in range(max(0, y0), min(self.height, y1)):
            yc = yy + 0.5
            hits = sorted(xa + (yc - ya) * k for ya, yb, xa, k in edges if ya <= yc < yb)
            for i in range(0, len(hits) - 1, 2):
                a0, a1 = _px_range(hits[i], hits[i + 1])
                self.span(yy, a0, a1, c)

    def line(self, x1, y1, x2, y2, c, width=1.0) -> None:
        c = _c4(c)
        if width <= 1.2:
            if self.aa:
                self._wu_line(x1, y1, x2, y2, c)
            else:
                self._bresenham(int(math.floor(x1)), int(math.floor(y1)), int(math.floor(x2)), int(math.floor(y2)), c)
            return
        dx, dy = x2 - x1, y2 - y1
        ln = math.hypot(dx, dy)
        hw = width / 2.0
        if ln > 0:
            nx, ny = -dy / ln * hw, dx / ln * hw
            self.polygon([x1 + nx, y1 + ny, x2 + nx, y2 + ny, x2 - nx, y2 - ny, x1 - nx, y1 - ny], c)
        # 圆头（与 GDI+ Round cap 一致）
        self.ellipse(x1 - hw, y1 - hw, width, width, fill=c)
        self.ellipse(x2 - hw, y2 - hw, width, width, fill=c)

    def polyline(self, pts: Sequence[float], c, width=1.0) -> None:
        n = len(pts) // 2
        for i in range(n - 1):
            self.line(pts[2 * i], pts[2 * i + 1], pts[2 * i + 2], pts[2 * i + 3], c, width)

    def _bresenham(self, x0, y0, x1, y1, c):
        dx, dy = abs(x1 - x0), -abs(y1 - y0)
        sx, sy = (1 if x0 < x1 else -1), (1 if y0 < y1 else -1)
        err = dx + dy
        a = c[3]
        while True:
            self.blend_px(x0, y0, c, a)
            if x0 == x1 and y0 == y1:
                break
            e2 = 2 * err
            if e2 >= dy:
                err += dy
                x0 += sx
            if e2 <= dx:
                err += dx
                y0 += sy

    def _wu_line(self, x0, y0, x1, y1, c):
        """Xiaolin Wu 抗锯齿细线。"""
        x0, y0, x1, y1 = x0 - 0.5, y0 - 0.5, x1 - 0.5, y1 - 0.5
        steep = abs(y1 - y0) > abs(x1 - x0)
        if steep:
            x0, y0, x1, y1 = y0, x0, y1, x1
        if x0 > x1:
            x0, x1, y0, y1 = x1, x0, y1, y0
        dx = x1 - x0
        grad = (y1 - y0) / dx if dx else 1.0
        a = c[3]
        xs, xe = int(round(x0)), int(round(x1))
        for x in range(xs, xe + 1):
            yf = y0 + grad * (x - x0)
            yi = int(math.floor(yf))
            f = yf - yi
            for yy, cov in ((yi, 1 - f), (yi + 1, f)):
                al = int(a * cov + 0.5)
                if steep:
                    self.blend_px(yy, x, c, al)
                else:
                    self.blend_px(x, yy, c, al)

    def noise(self, seed: int, count: int, lo: int, hi: int) -> None:
        """与 PowerShell 端完全相同的 LCG 噪点（Park–Miller，乘数 48271，模 2^31-1）。"""
        for x, y, v in lcg_noise_points(seed, count, lo, hi, self.width, self.height):
            o = (y * self.width + x) * 3
            self.px[o] = self.px[o + 1] = self.px[o + 2] = v

    def rotate(self, deg: float, bg) -> None:
        """绕画布中心旋转 deg 度（正值为顺时针，与 GDI+ RotateTransform 一致），画布尺寸不变。

        用三次剪切（Paeth）实现，最近邻采样；|deg| ≤ 45。
        """
        if abs(deg) > 45:
            raise ValueError("rotate 仅支持 |deg| <= 45")
        if deg == 0:
            return
        th = math.radians(deg)
        a = -math.tan(th / 2.0)
        b = math.sin(th)
        bgc = bytes(_c4(bg)[:3])
        self._shear_x(a, bgc)
        self._shear_y(b, bgc)
        self._shear_x(a, bgc)

    def _shear_x(self, a, bgc):
        W, H = self.width, self.height
        cy = H / 2.0
        src = self.px
        dst = bytearray(bgc * (W * H))
        for y in range(H):
            s = int(math.floor(a * (y + 0.5 - cy) + 0.5))
            o = y * W * 3
            if s >= 0:
                n = W - s
                if n > 0:
                    dst[o + 3 * s:o + 3 * W] = src[o:o + 3 * n]
            else:
                n = W + s
                if n > 0:
                    dst[o:o + 3 * n] = src[o - 3 * s:o + 3 * W]
        self.px = dst

    def _shear_y(self, b, bgc):
        W, H = self.width, self.height
        cx = W / 2.0
        src = self.px
        dst = bytearray(bgc * (W * H))
        x = 0
        while x < W:
            s = int(math.floor(b * (x + 0.5 - cx) + 0.5))
            x1 = x + 1
            while x1 < W and int(math.floor(b * (x1 + 0.5 - cx) + 0.5)) == s:
                x1 += 1
            n3 = 3 * (x1 - x)
            for y in range(max(0, s), min(H, H + s)):
                sy = y - s
                so = (sy * W + x) * 3
                do = (y * W + x) * 3
                dst[do:do + n3] = src[so:so + n3]
            x = x1
        self.px = dst

    # -- 文字 --
    def text(self, x, y, w, h, text, font, size, color, bold=False, align="left", stats=None) -> float:
        """用内置位图字体绘制一行文字（垂直居中于 [y, y+h)），返回实际宽度。"""
        c = _c4(color)
        size = float(size)
        fc = font_class(font)
        tw = sum(char_advance(ch, fc, size) for ch in text)
        if align == "center":
            cx = x + (w - tw) / 2.0
        elif align == "right":
            cx = x + w - tw
        else:
            cx = x
        sy = 0.1 * size
        top = y + (h - 0.8 * size) / 2.0
        boldoff = max(1, int(round(size * 0.05))) if bold else 0
        for ch in text:
            adv = char_advance(ch, fc, size)
            g = GLYPHS.get(ch)
            if g is not None:
                sx = (0.55 * size / 6.0) if fc == "mono" else ((0.5 * size / 6.0) if fc == "cjkmono" else 0.1 * size)
                gx = cx + (adv - 5 * sx) / 2.0
                self._glyph(g, gx, top, sx, sy, c, boldoff)
            elif ch in " \t　":
                pass
            else:
                if stats is not None:
                    stats["placeholders"] = stats.get("placeholders", 0) + 1
                    stats.setdefault("placeholder_chars", set()).add(ch)
                self._placeholder(ch, cx, top, adv, size, c)
            cx += adv
        return tw

    def _glyph(self, g, gx, top, sx, sy, c, boldoff):
        for r, bits in enumerate(g):
            if not bits:
                continue
            ry0 = int(round(top + r * sy))
            ry1 = max(ry0 + 1, int(round(top + (r + 1) * sy)))
            col = 0
            while col < 5:
                if bits & (0x10 >> col):
                    c0 = col
                    while col < 5 and bits & (0x10 >> col):
                        col += 1
                    px0 = int(round(gx + c0 * sx))
                    px1 = max(px0 + 1, int(round(gx + col * sx))) + boldoff
                    for yy in range(ry0, ry1):
                        self.span(yy, px0, px1, c)
                else:
                    col += 1

    def _placeholder(self, ch, cx, top, adv, size, c):
        """无法渲染的字符：画一个空心方框，内部 3×3 花纹由码位决定。"""
        side = min(adv * 0.86, 0.82 * size)
        bx = cx + (adv - side) / 2.0
        by = top - 0.04 * size
        t = max(1.0, size / 14.0)
        self.fill_rect(bx, by, side, t, c)
        self.fill_rect(bx, by + side - t, side, t, c)
        self.fill_rect(bx, by, t, side, c)
        self.fill_rect(bx + side - t, by, t, side, c)
        o = ord(ch)
        hsh = (o * 2654435761) & 0xFFFFFFFF
        cell = (side - 2 * t) / 3.0
        for i in range(9):
            if (hsh >> (i + 7)) & 1:
                ix, iy = i % 3, i // 3
                self.fill_rect(bx + t + ix * cell + cell * 0.2, by + t + iy * cell + cell * 0.2,
                               max(1.0, cell * 0.6), max(1.0, cell * 0.6), c)

    def copy(self) -> "Canvas":
        cv = Canvas.__new__(Canvas)
        cv.width, cv.height, cv.px, cv.aa = self.width, self.height, bytearray(self.px), self.aa
        return cv


def lcg_noise_points(seed: int, count: int, lo: int, hi: int, W: int, H: int):
    """生成噪点 (x, y, 灰度)。算法与 PowerShell 脚本逐位一致：
    st = st*48271 mod (2^31-1)；x = st mod W；再推进得 y = st mod H；再推进得 v = lo + st mod (hi-lo+1)。"""
    m = 2147483647
    st = int(seed) % m or 1
    span = int(hi) - int(lo) + 1
    for _ in range(int(count)):
        st = st * 48271 % m
        x = st % W
        st = st * 48271 % m
        y = st % H
        st = st * 48271 % m
        yield x, y, int(lo) + st % span


# ---------------------------------------------------------------------------
# 绘制指令解释器
# ---------------------------------------------------------------------------

def render_spec(spec: dict, aa: bool = False):
    """解释 images 模块生成的绘制指令 spec，返回 (Canvas, stats)。

    spec   与 PowerShell 端读取的 JSON 同构的 dict（version/width/height/bg/ops ...）
    aa     True 时细线使用 Wu 抗锯齿
    stats  {"placeholders": 占位方块个数, "placeholder_chars": set(未渲染字符)}
    """
    cv = Canvas(spec["width"], spec["height"], spec["bg"])
    cv.aa = aa
    stats: dict = {"placeholders": 0, "placeholder_chars": set()}
    for op in spec["ops"]:
        k = op["op"]
        if k == "fill_rect":
            cv.fill_rect(op["x"], op["y"], op["w"], op["h"], op["color"])
        elif k == "round_rect":
            cv.round_rect(op["x"], op["y"], op["w"], op["h"], op["r"], op["fill"], op["outline"], op["width"])
        elif k == "ellipse":
            cv.ellipse(op["x"], op["y"], op["w"], op["h"], op["fill"], op["outline"], op["width"])
        elif k == "line":
            cv.line(op["x1"], op["y1"], op["x2"], op["y2"], op["color"], op["width"])
        elif k == "polyline":
            cv.polyline(op["points"], op["color"], op["width"])
        elif k == "polygon":
            cv.polygon(op["points"], op["color"])
        elif k == "text":
            cv.text(op["x"], op["y"], op["w"], op["h"], op["text"], op["font"], op["size"], op["color"],
                    op["bold"], op["align"], stats)
        elif k == "noise":
            cv.noise(op["seed"], op["count"], op["lo"], op["hi"])
        elif k == "rotate":
            cv.rotate(op["deg"], op["bg"])
        else:
            raise ValueError("unknown op: %r" % k)
    return cv, stats


# ---------------------------------------------------------------------------
# PNG
# ---------------------------------------------------------------------------

def _png_chunk(tag: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)


def encode_png(cv: Canvas, level: int = 9) -> bytes:
    """PNG：8 位 RGB（颜色类型 2），每行过滤器 0（None），zlib 压缩，附 pHYs=96dpi。"""
    W, H = cv.width, cv.height
    stride = W * 3
    raw = bytearray()
    px = cv.px
    for y in range(H):
        raw.append(0)
        raw += px[y * stride:(y + 1) * stride]
    ihdr = struct.pack(">IIBBBBB", W, H, 8, 2, 0, 0, 0)
    phys = struct.pack(">IIB", 3780, 3780, 1)
    return (b"\x89PNG\r\n\x1a\n" + _png_chunk(b"IHDR", ihdr) + _png_chunk(b"pHYs", phys)
            + _png_chunk(b"IDAT", zlib.compress(bytes(raw), level)) + _png_chunk(b"IEND", b""))


# ---------------------------------------------------------------------------
# BMP
# ---------------------------------------------------------------------------

def encode_bmp(cv: Canvas) -> bytes:
    """BMP：BITMAPINFOHEADER，24 位 BGR，自下而上，行按 4 字节对齐，96dpi。"""
    W, H = cv.width, cv.height
    row = W * 3
    pad = (4 - row % 4) % 4
    img = bytearray()
    px = cv.px
    for y in range(H - 1, -1, -1):
        r = px[y * row:(y + 1) * row]
        b = bytearray(row)
        b[0::3] = r[2::3]
        b[1::3] = r[1::3]
        b[2::3] = r[0::3]
        img += b
        img += b"\x00" * pad
    size = 54 + len(img)
    fh = b"BM" + struct.pack("<IHHI", size, 0, 0, 54)
    ih = struct.pack("<IiiHHIIiiII", 40, W, H, 1, 24, 0, len(img), 3780, 3780, 0, 0)
    return fh + ih + bytes(img)


def decode_bmp(data: bytes) -> Canvas:
    """解码无压缩（BI_RGB）或 BI_BITFIELDS 的 24/32 位 BMP 为 Canvas（GDI+ 输出的 BMP 即此类）。"""
    if data[:2] != b"BM":
        raise ValueError("不是 BMP")
    off = struct.unpack("<I", data[10:14])[0]
    hsz = struct.unpack("<I", data[14:18])[0]
    W, H = struct.unpack("<ii", data[18:26])
    bpp = struct.unpack("<H", data[28:30])[0]
    comp = struct.unpack("<I", data[30:34])[0]
    if bpp not in (24, 32) or comp not in (0, 3):
        raise ValueError("仅支持 24/32 位无压缩 BMP（bpp=%d, comp=%d）" % (bpp, comp))
    top_down = H < 0
    H = abs(H)
    bypp = bpp // 8
    row = (W * bypp + 3) & ~3
    cv = Canvas(W, H)
    for y in range(H):
        sy = y if top_down else H - 1 - y
        r = data[off + sy * row: off + sy * row + W * bypp]
        o = y * W * 3
        line = bytearray(W * 3)
        line[0::3] = r[2::bypp]
        line[1::3] = r[1::bypp]
        line[2::3] = r[0::bypp]
        cv.px[o:o + W * 3] = line
    return cv


# ---------------------------------------------------------------------------
# GIF（256 色调色板 + LZW）
# ---------------------------------------------------------------------------

def _quantize(cv: Canvas, maxcolors: int = 256):
    """返回 (palette[list of (r,g,b)], indices bytes)。颜色数 ≤256 时精确；否则中位切分。"""
    from collections import Counter
    px = cv.px
    trip = list(zip(px[0::3], px[1::3], px[2::3]))
    cnt = Counter(trip)
    if len(cnt) <= maxcolors:
        pal = sorted(cnt, key=lambda c: (-cnt[c], c))
        idx = {c: i for i, c in enumerate(pal)}
        return pal, bytes(map(idx.__getitem__, trip))
    boxes = [sorted(cnt.items())]

    def score(box):
        if len(box) < 2:
            return (-1, 0)
        rng_ = max(max(c[0][k] for c in box) - min(c[0][k] for c in box) for k in range(3))
        return (rng_ * sum(n for _, n in box), len(box))

    while len(boxes) < maxcolors:
        bi = max(range(len(boxes)), key=lambda i: score(boxes[i]))
        box = boxes[bi]
        if len(box) < 2:
            break
        ranges = [max(c[0][k] for c in box) - min(c[0][k] for c in box) for k in range(3)]
        ch = ranges.index(max(ranges))
        box.sort(key=lambda it: (it[0][ch], it[0]))
        total = sum(n for _, n in box)
        acc = 0
        cut = 1
        for i, (_, n) in enumerate(box):
            acc += n
            if acc * 2 >= total:
                cut = min(max(1, i + 1), len(box) - 1)
                break
        boxes[bi:bi + 1] = [box[:cut], box[cut:]]
    pal = []
    idx = {}
    for i, box in enumerate(boxes):
        tot = sum(n for _, n in box)
        pal.append(tuple((sum(c[k] * n for c, n in box) + tot // 2) // tot for k in range(3)))
        for c, _ in box:
            idx[c] = i
    return pal, bytes(map(idx.__getitem__, trip))


def _lzw_encode(indices: bytes, mcs: int) -> bytes:
    """GIF 变长码 LZW：清除码 2^mcs，结束码 +1，码长从 mcs+1 增至 12，字典满 4096 时发清除码。"""
    clear = 1 << mcs
    eoi = clear + 1
    out = bytearray()
    acc = 0
    nb = 0
    cs = mcs + 1

    def emit(code, size):
        nonlocal acc, nb
        acc |= code << nb
        nb += size
        while nb >= 8:
            out.append(acc & 0xFF)
            acc >>= 8
            nb -= 8

    table: dict = {}
    nxt = eoi + 1
    emit(clear, cs)
    it = iter(indices)
    try:
        w = next(it)
    except StopIteration:
        emit(eoi, cs)
        if nb:
            out.append(acc & 0xFF)
        return bytes(out)
    for k in it:
        key = (w << 8) | k
        c = table.get(key)
        if c is not None:
            w = c
            continue
        emit(w, cs)
        if nxt < 4096:
            table[key] = nxt
            nxt += 1
            if nxt > (1 << cs) and cs < 12:
                cs += 1
        else:
            emit(clear, cs)
            table = {}
            nxt = eoi + 1
            cs = mcs + 1
        w = k
    emit(w, cs)
    emit(eoi, cs)
    if nb:
        out.append(acc & 0xFF)
    return bytes(out)


def encode_gif(cv: Canvas) -> bytes:
    """GIF89a：全局调色板（≤256 色），单帧，LZW 压缩，255 字节子块。"""
    pal, idx = _quantize(cv, 256)
    n = len(pal)
    bits = max(1, (n - 1).bit_length())
    tsize = 1 << bits
    mcs = max(2, bits)
    gct = b"".join(bytes(c) for c in pal) + b"\x00\x00\x00" * (tsize - n)
    W, H = cv.width, cv.height
    head = b"GIF89a" + struct.pack("<HHBBB", W, H, 0x80 | 0x70 | (bits - 1), 0, 0)
    desc = b"\x2c" + struct.pack("<HHHHB", 0, 0, W, H, 0)
    lz = _lzw_encode(idx, mcs)
    blocks = bytearray()
    for i in range(0, len(lz), 255):
        chunk = lz[i:i + 255]
        blocks.append(len(chunk))
        blocks += chunk
    blocks.append(0)
    return head + gct + desc + bytes([mcs]) + bytes(blocks) + b"\x3b"


# ---------------------------------------------------------------------------
# TIFF（基线 RGB，无压缩）
# ---------------------------------------------------------------------------

def packbits(row: bytes) -> bytes:
    """TIFF PackBits（压缩码 32773）编码一行：重复 ≥3 次的字节用游程，其余用字面量块（每块 ≤128）。"""
    out = bytearray()
    n = len(row)
    i = 0
    while i < n:
        j = i + 1
        while j < n and j - i < 128 and row[j] == row[i]:
            j += 1
        if j - i >= 3:
            out.append(257 - (j - i))
            out.append(row[i])
            i = j
            continue
        k = i
        while k < n and k - i < 128:
            if k + 2 < n and row[k] == row[k + 1] == row[k + 2]:
                break
            k += 1
        out.append(k - i - 1)
        out += row[i:k]
        i = k
    return bytes(out)


def tiff_lzw(data: bytes) -> bytes:
    """TIFF LZW（压缩码 5，与 libtiff 兼容）：MSB 优先打包，Clear=256、EOI=257，码长 9→12；
    新码到达 512/1024/2048 时加宽（解码端表现为"提前一码"加宽），表项到 4094 时发 Clear 重置。"""
    out = bytearray()
    acc = 0
    nb = 0

    def put(code, width):
        nonlocal acc, nb
        acc = (acc << width) | code
        nb += width
        while nb >= 8:
            nb -= 8
            out.append((acc >> nb) & 0xFF)
        acc &= (1 << nb) - 1

    nbits = 9
    free = 258
    table: dict = {}
    put(256, nbits)
    if not data:
        put(257, nbits)
    else:
        ent = data[0]
        for c in data[1:]:
            key = (ent << 8) | c
            v = table.get(key)
            if v is not None:
                ent = v
                continue
            put(ent, nbits)
            ent = c
            table[key] = free
            free += 1
            if free == 4094:
                put(256, nbits)
                table = {}
                free = 258
                nbits = 9
            elif free > (1 << nbits) - 1:
                nbits += 1
        put(ent, nbits)
        put(257, nbits)
    if nb:
        out.append((acc << (8 - nb)) & 0xFF)
    return bytes(out)


def encode_tiff(cv: Canvas, strip_bytes: int = 8192, compression: str = "none") -> bytes:
    """TIFF 6.0 基线 RGB：小端 II，按约 8KB 分条带，96dpi，IFD 标签升序。

    compression  "none"（默认，Compression=1，基线）；"packbits"（基线 PackBits，Compression=32773，
                 每行独立压缩；交错 RGB 只有灰色游程能压缩，彩色截图效果有限）；"lzw"（Compression=5，
                 TIFF 6.0 扩展但所有主流读取器与 GDI+ 都支持，截图类可缩小一个数量级）
    """
    W, H = cv.width, cv.height
    row = W * 3
    rps = max(1, strip_bytes // row)
    nstrips = (H + rps - 1) // rps
    pb = compression == "packbits"
    lz = compression == "lzw"
    if compression not in ("none", "packbits", "lzw"):
        raise ValueError("compression 只能是 none / packbits / lzw")
    out = bytearray(b"II*\x00\x00\x00\x00\x00")
    offsets, counts = [], []
    for s in range(nstrips):
        y0, y1 = s * rps, min(H, (s + 1) * rps)
        offsets.append(len(out))
        if pb:
            chunk = b"".join(packbits(cv.px[y * row:(y + 1) * row]) for y in range(y0, y1))
        elif lz:
            chunk = tiff_lzw(bytes(cv.px[y0 * row:y1 * row]))
        else:
            chunk = cv.px[y0 * row:y1 * row]
        counts.append(len(chunk))
        out += chunk
        if len(out) % 2:
            out.append(0)

    def put(data: bytes) -> int:
        if len(out) % 2:
            out.append(0)
        o = len(out)
        out.extend(data)
        return o

    bps_off = put(struct.pack("<HHH", 8, 8, 8))
    xres_off = put(struct.pack("<II", 96, 1))
    yres_off = put(struct.pack("<II", 96, 1))
    sw = put(b"fmtkit\x00")
    if nstrips > 1:
        so_off = put(struct.pack("<%dI" % nstrips, *offsets))
        sc_off = put(struct.pack("<%dI" % nstrips, *counts))
    else:
        so_off, sc_off = offsets[0], counts[0]
    SHORT, LONG, RATIONAL, ASCII = 3, 4, 5, 2
    entries = [
        (254, LONG, 1, 0),
        (256, LONG, 1, W),
        (257, LONG, 1, H),
        (258, SHORT, 3, bps_off),
        (259, SHORT, 1, 32773 if pb else (5 if lz else 1)),
        (262, SHORT, 1, 2),
        (273, LONG, nstrips, so_off),
        (277, SHORT, 1, 3),
        (278, LONG, 1, rps),
        (279, LONG, nstrips, sc_off),
        (282, RATIONAL, 1, xres_off),
        (283, RATIONAL, 1, yres_off),
        (284, SHORT, 1, 1),
        (296, SHORT, 1, 2),
        (305, ASCII, 7, sw),
    ]
    if len(out) % 2:
        out.append(0)
    ifd = len(out)
    out += struct.pack("<H", len(entries))
    for tag, typ, count, val in entries:
        if typ == SHORT and count == 1:
            out += struct.pack("<HHIHH", tag, typ, count, val, 0)
        else:
            out += struct.pack("<HHII", tag, typ, count, val)
    out += struct.pack("<I", 0)
    out[4:8] = struct.pack("<I", ifd)
    return bytes(out)


# ---------------------------------------------------------------------------
# JPEG（baseline 顺序 DCT，标准哈夫曼表）
# ---------------------------------------------------------------------------

def _zigzag():
    zz = []
    for s in range(15):
        rows = range(max(0, s - 7), min(s, 7) + 1)
        if s % 2 == 0:
            for r in reversed(rows):
                zz.append(r * 8 + (s - r))
        else:
            for r in rows:
                zz.append(r * 8 + (s - r))
    return zz


ZIGZAG = _zigzag()  # 之字形位置 -> 自然顺序下标

STD_LUMA_Q = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55,
    14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62,
    18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92,
    49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99]
STD_CHROMA_Q = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99,
    24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99] + [99] * 32

DC_LUMA_BITS = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0]
DC_LUMA_VALS = list(range(12))
DC_CHROMA_BITS = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0]
DC_CHROMA_VALS = list(range(12))
AC_LUMA_BITS = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d]
AC_LUMA_VALS = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
    0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa]
AC_CHROMA_BITS = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77]
AC_CHROMA_VALS = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
    0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
    0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
    0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
    0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa]

_AC_SYMS = {0x00, 0xF0} | {(r << 4) | s for r in range(16) for s in range(1, 11)}
assert len(AC_LUMA_VALS) == sum(AC_LUMA_BITS) == 162 and set(AC_LUMA_VALS) == _AC_SYMS
assert len(AC_CHROMA_VALS) == sum(AC_CHROMA_BITS) == 162 and set(AC_CHROMA_VALS) == _AC_SYMS


def huff_codes(bits: Sequence[int], vals: Sequence[int]) -> dict:
    """JPEG Annex C：由 BITS/HUFFVAL 生成 {符号: (码, 码长)}。"""
    codes = {}
    code = 0
    k = 0
    for ln in range(1, 17):
        for _ in range(bits[ln - 1]):
            codes[vals[k]] = (code, ln)
            code += 1
            k += 1
        code <<= 1
    return codes


def quant_table(base: Sequence[int], quality: int) -> list:
    """IJG 质量缩放：q<50 时 5000/q，否则 200-2q。返回自然顺序的 64 项。"""
    q = max(1, min(100, int(quality)))
    scale = 5000 // q if q < 50 else 200 - 2 * q
    return [max(1, min(255, (b * scale + 50) // 100)) for b in base]


_DCT_A = [[(math.sqrt(0.5) if u == 0 else 1.0) / 2.0 * math.cos((2 * x + 1) * u * math.pi / 16.0)
           for x in range(8)] for u in range(8)]


def _fdct_quant(blk: list, rq: list) -> list:
    """blk：64 个已减 128 的样本（自然顺序）；rq：64 个量化倒数。返回之字形顺序的量化系数。"""
    first = blk[0]
    if blk.count(first) == 64:
        out = [0] * 64
        f = first * 8.0 * rq[0]
        out[0] = int(f + 0.5) if f >= 0 else -int(-f + 0.5)
        return out
    A = _DCT_A
    rows = [blk[i:i + 8] for i in range(0, 64, 8)]
    t = [[sum(map(mul, A[u], r)) for u in range(8)] for r in rows]
    cols = [[t[y][u] for y in range(8)] for u in range(8)]
    F = [0.0] * 64
    for v in range(8):
        Av = A[v]
        for u in range(8):
            F[v * 8 + u] = sum(map(mul, Av, cols[u]))
    out = []
    for k in ZIGZAG:
        f = F[k] * rq[k]
        out.append(int(f + 0.5) if f >= 0 else -int(-f + 0.5))
    return out


class _JpegBits:
    def __init__(self):
        self.out = bytearray()
        self.acc = 0
        self.n = 0

    def put(self, code: int, ln: int):
        self.acc = (self.acc << ln) | code
        self.n += ln
        while self.n >= 8:
            self.n -= 8
            b = (self.acc >> self.n) & 0xFF
            self.out.append(b)
            if b == 0xFF:
                self.out.append(0)
        self.acc &= (1 << self.n) - 1

    def flush(self):
        if self.n:
            self.put((1 << (8 - self.n)) - 1, 8 - self.n)


def _enc_block(bw: _JpegBits, zz: list, pred: int, dct: dict, act: dict) -> int:
    dc = zz[0]
    diff = dc - pred
    a = -diff if diff < 0 else diff
    s = a.bit_length()
    c, ln = dct[s]
    bw.put(c, ln)
    if s:
        bw.put(diff if diff >= 0 else diff + (1 << s) - 1, s)
    run = 0
    last = 63
    while last > 0 and zz[last] == 0:
        last -= 1
    for i in range(1, last + 1):
        v = zz[i]
        if v == 0:
            run += 1
            continue
        while run > 15:
            c, ln = act[0xF0]
            bw.put(c, ln)
            run -= 16
        a = -v if v < 0 else v
        s = a.bit_length()
        c, ln = act[(run << 4) | s]
        bw.put(c, ln)
        bw.put(v if v >= 0 else v + (1 << s) - 1, s)
        run = 0
    if last < 63:
        c, ln = act[0x00]
        bw.put(c, ln)
    return dc


def _seg(marker: int, payload: bytes) -> bytes:
    return struct.pack(">HH", 0xFF00 | marker, len(payload) + 2) + payload


def encode_jpeg(cv: Canvas, quality: int = 90, subsampling: str = "420") -> bytes:
    """baseline 顺序 DCT JPEG（JFIF 1.01，3 分量 YCbCr，Annex K 标准量化表与哈夫曼表）。

    quality      1–100（IJG 缩放）
    subsampling  "420"（亮度 2×2 采样，MCU 16×16）或 "444"
    """
    W, H = cv.width, cv.height
    sub = 2 if str(subsampling) == "420" else 1
    mcu = 8 * sub
    PW, PH = (W + mcu - 1) // mcu * mcu, (H + mcu - 1) // mcu * mcu
    px = cv.px
    Y = [0.0] * (PW * PH)
    Cb = [0.0] * (PW * PH)
    Cr = [0.0] * (PW * PH)
    cache: dict = {}
    for y in range(PH):
        sy = min(y, H - 1)
        o = sy * W * 3
        line = px[o:o + W * 3]
        base = y * PW
        for x in range(PW):
            i = min(x, W - 1) * 3
            key = (line[i] << 16) | (line[i + 1] << 8) | line[i + 2]
            v = cache.get(key)
            if v is None:
                r, g, b = line[i], line[i + 1], line[i + 2]
                v = (0.299 * r + 0.587 * g + 0.114 * b - 128.0,
                     -0.168736 * r - 0.331264 * g + 0.5 * b,
                     0.5 * r - 0.418688 * g - 0.081312 * b)
                cache[key] = v
            Y[base + x], Cb[base + x], Cr[base + x] = v
    if sub == 2:
        CW, CH = PW // 2, PH // 2
        Cb2 = [0.0] * (CW * CH)
        Cr2 = [0.0] * (CW * CH)
        for y in range(CH):
            r0, r1 = 2 * y * PW, (2 * y + 1) * PW
            for x in range(CW):
                a = r0 + 2 * x
                b = r1 + 2 * x
                Cb2[y * CW + x] = (Cb[a] + Cb[a + 1] + Cb[b] + Cb[b + 1]) * 0.25
                Cr2[y * CW + x] = (Cr[a] + Cr[a + 1] + Cr[b] + Cr[b + 1]) * 0.25
        Cb, Cr = Cb2, Cr2
    else:
        CW = PW
    qy = quant_table(STD_LUMA_Q, quality)
    qc = quant_table(STD_CHROMA_Q, quality)
    rqy = [1.0 / q for q in qy]
    rqc = [1.0 / q for q in qc]
    dly, aly = huff_codes(DC_LUMA_BITS, DC_LUMA_VALS), huff_codes(AC_LUMA_BITS, AC_LUMA_VALS)
    dlc, alc = huff_codes(DC_CHROMA_BITS, DC_CHROMA_VALS), huff_codes(AC_CHROMA_BITS, AC_CHROMA_VALS)

    def block(plane, pw, bx, by):
        b = []
        for r in range(8):
            o = (by + r) * pw + bx
            b.extend(plane[o:o + 8])
        return b

    bw = _JpegBits()
    py = pcb = pcr = 0
    for my in range(0, PH, mcu):
        for mx in range(0, PW, mcu):
            for dy in range(0, mcu, 8):
                for dx in range(0, mcu, 8):
                    py = _enc_block(bw, _fdct_quant(block(Y, PW, mx + dx, my + dy), rqy), py, dly, aly)
            cx, cy = mx // sub, my // sub
            pcb = _enc_block(bw, _fdct_quant(block(Cb, CW, cx, cy), rqc), pcb, dlc, alc)
            pcr = _enc_block(bw, _fdct_quant(block(Cr, CW, cx, cy), rqc), pcr, dlc, alc)
    bw.flush()
    out = bytearray(b"\xff\xd8")
    out += _seg(0xE0, b"JFIF\x00" + struct.pack(">BBBHHBB", 1, 1, 1, 96, 96, 0, 0))
    out += _seg(0xDB, b"\x00" + bytes(qy[k] for k in ZIGZAG) + b"\x01" + bytes(qc[k] for k in ZIGZAG))
    samp = 0x22 if sub == 2 else 0x11
    out += _seg(0xC0, struct.pack(">BHHB", 8, H, W, 3) + bytes([1, samp, 0, 2, 0x11, 1, 3, 0x11, 1]))
    dht = b""
    for tc_th, bits, vals in ((0x00, DC_LUMA_BITS, DC_LUMA_VALS), (0x10, AC_LUMA_BITS, AC_LUMA_VALS),
                              (0x01, DC_CHROMA_BITS, DC_CHROMA_VALS), (0x11, AC_CHROMA_BITS, AC_CHROMA_VALS)):
        dht += bytes([tc_th]) + bytes(bits) + bytes(vals)
    out += _seg(0xC4, dht)
    out += _seg(0xDA, bytes([3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]))
    out += bw.out
    out += b"\xff\xd9"
    return bytes(out)


# ---------------------------------------------------------------------------
# WebP（VP8L 无损）
# ---------------------------------------------------------------------------

class _LSB:
    def __init__(self):
        self.buf = bytearray()
        self.acc = 0
        self.n = 0

    def put(self, v: int, nbits: int):
        if nbits == 0:
            return
        self.acc |= (v & ((1 << nbits) - 1)) << self.n
        self.n += nbits
        while self.n >= 8:
            self.buf.append(self.acc & 0xFF)
            self.acc >>= 8
            self.n -= 8

    def finish(self) -> bytes:
        if self.n:
            self.buf.append(self.acc & 0xFF)
            self.acc = 0
            self.n = 0
        return bytes(self.buf)


def huffman_lengths(freqs: Sequence[int], limit: int) -> list:
    """由频数构造码长（≤limit），确定性；至少两个符号时保证码是完备的。"""
    import heapq
    n = len(freqs)
    syms = [i for i in range(n) if freqs[i] > 0]
    lens = [0] * n
    if not syms:
        return lens
    if len(syms) == 1:
        lens[syms[0]] = 1
        return lens
    floor_ = 0
    while True:
        heap = [(max(freqs[s], floor_), s, (s,)) for s in syms]
        heapq.heapify(heap)
        depth = {s: 0 for s in syms}
        tie = n
        while len(heap) > 1:
            f1, _, a = heapq.heappop(heap)
            f2, _, b = heapq.heappop(heap)
            for s in a + b:
                depth[s] += 1
            heapq.heappush(heap, (f1 + f2, tie, a + b))
            tie += 1
        if max(depth.values()) <= limit:
            for s, d in depth.items():
                lens[s] = d
            return lens
        floor_ = max(1, floor_ * 2) if floor_ else max(1, max(freqs) >> limit)


def canonical_codes(lens: Sequence[int]) -> list:
    """DEFLATE/VP8L 规范哈夫曼码（码长相同时按符号序）。返回每个符号的码值（未反转）。"""
    maxl = max(lens) if lens else 0
    bl_count = [0] * (maxl + 1)
    for l in lens:
        if l:
            bl_count[l] += 1
    code = 0
    nxt = [0] * (maxl + 2)
    for b in range(1, maxl + 1):
        code = (code + bl_count[b - 1]) << 1 if b > 1 else 0
        nxt[b] = code
    codes = [0] * len(lens)
    for s, l in enumerate(lens):
        if l:
            codes[s] = nxt[l]
            nxt[l] += 1
    return codes


def _rev(c: int, n: int) -> int:
    r = 0
    for _ in range(n):
        r = (r << 1) | (c & 1)
        c >>= 1
    return r


_CL_ORDER = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]


def _write_prefix_code(bw: _LSB, freqs: list) -> list:
    """写出一个前缀码，返回 [(反转码, 码长)]（单符号时码长 0）。"""
    n = len(freqs)
    used = [i for i in range(n) if freqs[i] > 0]
    if len(used) <= 1 and (not used or used[0] < 256):
        s = used[0] if used else 0
        bw.put(1, 1)          # simple code
        bw.put(0, 1)          # num_symbols - 1 = 0
        if s < 2:
            bw.put(0, 1)      # is_first_8bits = 0
            bw.put(s, 1)
        else:
            bw.put(1, 1)
            bw.put(s, 8)
        return [(0, 0)] * n
    if len(used) == 1:
        freqs = list(freqs)
        freqs[0 if used[0] != 0 else 1] = 1
    lens = huffman_lengths(freqs, 15)
    # 码长序列 -> 码长码符号（0..15 字面值；17：3–10 个 0；18：11–138 个 0）
    seq = []
    i = 0
    while i < n:
        l = lens[i]
        if l == 0:
            j = i
            while j < n and lens[j] == 0:
                j += 1
            run = j - i
            while run >= 11:
                k = min(run, 138)
                seq.append((18, k - 11, 7))
                run -= k
            if run >= 3:
                seq.append((17, run - 3, 3))
                run = 0
            seq.extend((0, 0, 0) for _ in range(run))
            i = j
        else:
            seq.append((l, 0, 0))
            i += 1
    clf = [0] * 19
    for s, _, _ in seq:
        clf[s] += 1
    if sum(1 for f in clf if f) == 1:
        clf[0 if seq[0][0] != 0 else 1] += 1  # 避免码长码只有一个符号（解码器会按 0 位读取）
    cll = huffman_lengths(clf, 7)
    clc = canonical_codes(cll)
    num = 19
    while num > 4 and cll[_CL_ORDER[num - 1]] == 0:
        num -= 1
    bw.put(0, 1)              # normal code
    bw.put(num - 4, 4)
    for k in range(num):
        bw.put(cll[_CL_ORDER[k]], 3)
    bw.put(0, 1)              # max_symbol = alphabet size
    for s, ev, eb in seq:
        bw.put(_rev(clc[s], cll[s]), cll[s])
        if eb:
            bw.put(ev, eb)
    codes = canonical_codes(lens)
    return [(_rev(codes[s], lens[s]), lens[s]) for s in range(n)]


def _prefix_encode(v: int):
    """VP8L 长度/距离前缀编码：v>=1，返回 (前缀符号, 额外位数, 额外位值)。"""
    d = v - 1
    if d < 4:
        return d, 0, 0
    h = d.bit_length() - 1
    second = (d >> (h - 1)) & 1
    eb = h - 1
    return 2 * h + second, eb, d & ((1 << eb) - 1)


def encode_webp(cv: Canvas) -> bytes:
    """WebP 无损（RIFF/WEBP/VP8L）：无变换、无颜色缓存、单组前缀码；
    LZ77 只用"左侧像素"（距离码 2）和"上方像素"（距离码 1）两种回溯，适合截图类大面积纯色。"""
    W, H = cv.width, cv.height
    if W > 16384 or H > 16384:
        raise ValueError("VP8L 尺寸上限 16384")
    px = cv.px
    pix = [(r << 16) | (g << 8) | b for r, g, b in zip(px[0::3], px[1::3], px[2::3])]
    N = len(pix)
    tokens = []   # ("L", argb) 或 ("C", length, dist_code)
    i = 0
    while i < N:
        best_len, best_code = 0, 0
        lim = min(4096, N - i)
        if i >= W:
            j = 0
            while j < lim and pix[i + j] == pix[i + j - W]:
                j += 1
            best_len, best_code = j, 1
        if i >= 1 and best_len < lim:
            j = 0
            p = pix[i - 1]
            while j < lim and pix[i + j] == p:
                j += 1
            if j > best_len:
                best_len, best_code = j, 2
        if best_len >= 3:
            tokens.append((1, best_len, best_code))
            i += best_len
        else:
            tokens.append((0, pix[i], 0))
            i += 1
    fg, fr, fb, fa, fd = [0] * 280, [0] * 256, [0] * 256, [0] * 256, [0] * 40
    for t in tokens:
        if t[0] == 0:
            v = t[1]
            fg[(v >> 8) & 0xFF] += 1
            fr[(v >> 16) & 0xFF] += 1
            fb[v & 0xFF] += 1
            fa[255] += 1
        else:
            fg[256 + _prefix_encode(t[1])[0]] += 1
            fd[_prefix_encode(t[2])[0]] += 1
    bw = _LSB()
    bw.put(0x2F, 8)
    bw.put(W - 1, 14)
    bw.put(H - 1, 14)
    bw.put(0, 1)      # alpha_is_used
    bw.put(0, 3)      # version
    bw.put(0, 1)      # 无变换
    bw.put(0, 1)      # 无颜色缓存
    bw.put(0, 1)      # 无 meta 前缀码
    cg = _write_prefix_code(bw, fg)
    cr = _write_prefix_code(bw, fr)
    cb = _write_prefix_code(bw, fb)
    ca = _write_prefix_code(bw, fa)
    cd = _write_prefix_code(bw, fd)
    put = bw.put
    for t in tokens:
        if t[0] == 0:
            v = t[1]
            c, l = cg[(v >> 8) & 0xFF]
            put(c, l)
            c, l = cr[(v >> 16) & 0xFF]
            put(c, l)
            c, l = cb[v & 0xFF]
            put(c, l)
            c, l = ca[255]
            put(c, l)
        else:
            ps, eb, ev = _prefix_encode(t[1])
            c, l = cg[256 + ps]
            put(c, l)
            put(ev, eb)
            ps, eb, ev = _prefix_encode(t[2])
            c, l = cd[ps]
            put(c, l)
            put(ev, eb)
    data = bw.finish()
    chunk = b"VP8L" + struct.pack("<I", len(data)) + data + (b"\x00" if len(data) % 2 else b"")
    return b"RIFF" + struct.pack("<I", 4 + len(chunk)) + b"WEBP" + chunk


# ---------------------------------------------------------------------------
# 统一入口
# ---------------------------------------------------------------------------

def encode(cv: Canvas, fmt: str, quality: int = 90, subsampling: str = "420",
           tiff_compression: str = "none") -> bytes:
    """按格式名编码。fmt：png/jpeg(jpg)/bmp/gif/tiff(tif)/webp；tiff_compression：none/packbits/lzw。"""
    f = fmt.lower()
    if f == "png":
        return encode_png(cv)
    if f in ("jpeg", "jpg"):
        return encode_jpeg(cv, quality, subsampling)
    if f == "bmp":
        return encode_bmp(cv)
    if f == "gif":
        return encode_gif(cv)
    if f in ("tiff", "tif"):
        return encode_tiff(cv, compression=tiff_compression)
    if f == "webp":
        return encode_webp(cv)
    raise ValueError("不支持的格式: %r" % fmt)
