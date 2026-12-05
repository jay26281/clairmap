"""fmtkit.images：把文字渲染成图片（PNG / JPEG / BMP / GIF / TIFF / WebP），生成逼真的"截图"与模拟扫描件。

两条渲染路径，同一份"绘制指令"
--------------------------------
所有公共函数先在 Python 里排版，生成一份与后端无关的绘制指令（spec：画布尺寸、背景色、
ops 列表——填充矩形、圆角矩形、椭圆、线、折线、多边形、文字、噪点、旋转），然后：

1. PowerShell / GDI+ 主路径（Windows，用户机器）：spec 写成 UTF-8 JSON 临时文件，
   内置的 .ps1 脚本（UTF-8 with BOM）用
   ``powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File render.ps1 -Spec spec.json -Out out.png``
   调用，脚本内 Add-Type System.Drawing，按指令用 Graphics 绘制（文字用真实字体：
   Microsoft YaHei / SimSun / SimHei / Consolas，TextRenderingHint=AntiAlias），按格式用 ImageFormat
   保存（JPEG 用 EncoderParameters 设质量）。GDI+ 不能输出 WebP：此时脚本输出 BMP，再由
   fmtkit.raster 转成 WebP（VP8L 无损）。
2. 纯 Python 回退（没有 PowerShell 时自动使用；backend="python" 可强制）：fmtkit.raster 解释同一份
   spec，内置 5×7 点阵字体放大绘制 ASCII；中文等字符画成"占位方块"，meta["cjk_rendered"]=False。
   编码器全部自写（PNG/BMP/GIF/TIFF/JPEG/WebP）。

返回值
------
所有函数返回 fmtkit.common.Artifact：
    data   图片字节
    texts  实际绘制的文字行（按阅读顺序；与 meta["ocr_lines"] 相同）
    ext    推荐扩展名（png/jpg/bmp/gif/tif/webp）
    meta   {"ocr_lines": [...], "backend": "powershell"|"python", "cjk_rendered": bool,
            "format", "width", "height", ...}
manifest 登记时 ManifestBuilder.add 会自动把 meta["ocr_lines"] 作为 ocr_text。

确定性：同样的参数（含 rng 种子）两次调用输出字节完全一致（同一台机器、同一后端）。
"""
from __future__ import annotations

import codecs
import datetime as _dt
import json
import math
import os
import re
import shutil
import subprocess
import tempfile
import warnings
from typing import Iterable, List, Optional, Sequence, Union
from urllib.parse import unquote

from . import raster
from .common import DEFAULT_DT, TEST_MARKER, Artifact

__all__ = [
    "render_text", "terminal_screenshot", "login_screen", "table_screenshot", "chat_screenshot",
    "dashboard_screenshot", "scanned_document", "small_png", "small_jpeg", "small_image",
    "backend_available", "powershell_script", "write_powershell_script", "Scene", "render_scene",
    "set_python_antialias", "set_tiff_compression", "wrap_text", "OP_SCHEMA", "TOP_KEYS", "FONT_YAHEI", "FONT_SIMSUN", "FONT_SIMHEI",
    "FONT_CONSOLAS", "FORMATS",
]

FONT_YAHEI = "Microsoft YaHei"
FONT_SIMSUN = "SimSun"
FONT_SIMHEI = "SimHei"
FONT_CONSOLAS = "Consolas"
_CJK_FALLBACK = FONT_YAHEI          # Consolas 没有汉字：等宽文字里的汉字/特殊符号单独用雅黑绘制

#: 支持的格式名（及别名）
FORMATS = ("png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp")
_FMT = {"png": ("png", "png"), "jpg": ("jpeg", "jpg"), "jpeg": ("jpeg", "jpg"), "bmp": ("bmp", "bmp"),
        "gif": ("gif", "gif"), "tif": ("tiff", "tif"), "tiff": ("tiff", "tiff"), "webp": ("webp", "webp")}
_GDI_FORMATS = ("png", "jpeg", "bmp", "gif", "tiff")

#: 每种绘制指令的字段（Python 端生成的字段必须与此完全一致；PowerShell 脚本读取的字段由自检脚本静态核对）
OP_SCHEMA = {
    "fill_rect": ("x", "y", "w", "h", "color"),
    "round_rect": ("x", "y", "w", "h", "r", "fill", "outline", "width"),
    "ellipse": ("x", "y", "w", "h", "fill", "outline", "width"),
    "line": ("x1", "y1", "x2", "y2", "color", "width"),
    "polyline": ("points", "color", "width"),
    "polygon": ("points", "color"),
    "text": ("x", "y", "w", "h", "text", "font", "size", "bold", "color", "align"),
    "noise": ("seed", "count", "lo", "hi"),
    "rotate": ("deg", "bg"),
}
#: spec 顶层字段
TOP_KEYS = ("version", "width", "height", "bg", "format", "quality", "text_hint", "ops")

_PY_AA = False
_TIFF_COMPRESSION = "none"
_PS_FAILED: Optional[str] = None   # backend="auto" 下 PowerShell 首次失败后，本进程内不再尝试
_PS_TIMEOUT = int(os.environ.get("FMTKIT_PS_TIMEOUT", "180"))

# 字体名的本地化别名（GDI+ 在中文系统上可能返回中文族名）
_FONT_ALIASES = {
    "microsoft yahei": {"microsoft yahei", "微软雅黑"},
    "simsun": {"simsun", "宋体"},
    "simhei": {"simhei", "黑体"},
    "nsimsun": {"nsimsun", "新宋体"},
}


def set_tiff_compression(mode: str) -> None:
    """纯 Python 编码 TIFF 时的压缩方式："none"（默认，基线无压缩）、"packbits"（基线 PackBits）、
    "lzw"（TIFF LZW，体积小，大图建议使用，避免超过单文件 2MB 上限）。
    GDI+ 原生编码器输出的 TIFF 不受影响（GDI+ 默认 LZW）。"""
    global _TIFF_COMPRESSION
    if mode not in ("none", "packbits", "lzw"):
        raise ValueError("mode 只能是 none / packbits / lzw")
    _TIFF_COMPRESSION = mode


def set_python_antialias(flag: bool) -> None:
    """纯 Python 后端的细线是否用 Wu 抗锯齿（默认关闭，文字始终为点阵）。"""
    global _PY_AA
    _PY_AA = bool(flag)


# ---------------------------------------------------------------------------
# PowerShell 脚本（Windows PowerShell 5.1 语法；只含 ASCII，写盘时加 UTF-8 BOM）
# ---------------------------------------------------------------------------
PS_SCRIPT = r"""# fmtkit.images GDI+ renderer for Windows PowerShell 5.1 (.NET Framework System.Drawing)
# Usage:
#   powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File render.ps1 -Spec spec.json -Out out.png
# The JSON spec is produced by fmtkit/images.py (Scene.spec). Every field read here is emitted there;
# fmtkit/_selftest/images_check.py checks that statically. Exit code 0 = success, 2 = rendering error.
param(
    [Parameter(Mandatory = $true)][string]$Spec,
    [Parameter(Mandatory = $true)][string]$Out
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

function Get-Color($c) {
    return [System.Drawing.Color]::FromArgb([int]$c[3], [int]$c[0], [int]$c[1], [int]$c[2])
}

function Get-Points($flat) {
    $n = [int]($flat.Count / 2)
    $pts = New-Object 'System.Drawing.PointF[]' $n
    for ($i = 0; $i -lt $n; $i++) {
        $pts[$i] = [System.Drawing.PointF]::new([single]$flat[2 * $i], [single]$flat[2 * $i + 1])
    }
    return ,$pts
}

function New-Canvas([int]$w, [int]$h) {
    $b = [System.Drawing.Bitmap]::new($w, $h, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $b.SetResolution([single]96, [single]96)
    return $b
}

function New-Gfx($b, [string]$hint) {
    $gr = [System.Drawing.Graphics]::FromImage($b)
    $gr.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $gr.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::Half
    $gr.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBilinear
    if ($hint -eq 'cleartype') {
        $gr.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::ClearTypeGridFit
    } elseif ($hint -eq 'antialias_gridfit') {
        $gr.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
    } else {
        $gr.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAlias
    }
    return $gr
}

function New-RoundPath([single]$x, [single]$y, [single]$w, [single]$h, [single]$r) {
    $p = [System.Drawing.Drawing2D.GraphicsPath]::new()
    $rr = [Math]::Min([double]$r, [Math]::Min([double]$w / 2.0, [double]$h / 2.0))
    if ($rr -le 0) {
        $p.AddRectangle([System.Drawing.RectangleF]::new($x, $y, $w, $h))
        return $p
    }
    $d = [single](2.0 * $rr)
    $p.AddArc([single]$x, [single]$y, $d, $d, [single]180, [single]90)
    $p.AddArc([single]($x + $w - $d), [single]$y, $d, $d, [single]270, [single]90)
    $p.AddArc([single]($x + $w - $d), [single]($y + $h - $d), $d, $d, [single]0, [single]90)
    $p.AddArc([single]$x, [single]($y + $h - $d), $d, $d, [single]90, [single]90)
    $p.CloseFigure()
    return $p
}

function New-RoundPen($c, [double]$width) {
    $pen = [System.Drawing.Pen]::new((Get-Color $c), [single]$width)
    $pen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
    $pen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $pen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    return $pen
}

function Get-Font($cache, [string]$name, [double]$size, [bool]$bold) {
    $key = $name + '|' + $size.ToString('R', [System.Globalization.CultureInfo]::InvariantCulture) + '|' + $bold.ToString()
    if (-not $cache.ContainsKey($key)) {
        $style = [System.Drawing.FontStyle]::Regular
        if ($bold) { $style = [System.Drawing.FontStyle]::Bold }
        $f = [System.Drawing.Font]::new($name, [single]$size, $style, [System.Drawing.GraphicsUnit]::Pixel)
        [Console]::Out.WriteLine('FONT-NAME: ' + [Uri]::EscapeDataString($name) + ' -> ' + [Uri]::EscapeDataString($f.Name))
        $cache[$key] = $f
    }
    return $cache[$key]
}

$code = 0
$bmp = $null
$g = $null
$fonts = @{}
try {
    Add-Type -AssemblyName System.Drawing
    $raw = Get-Content -LiteralPath $Spec -Raw -Encoding UTF8
    $s = ConvertFrom-Json -InputObject $raw
    if ([int]$s.version -ne 1) { throw ('unsupported spec version: ' + $s.version) }
    $W = [int]$s.width
    $H = [int]$s.height
    $hint = [string]$s.text_hint
    $bmp = New-Canvas $W $H
    $g = New-Gfx $bmp $hint
    $g.Clear((Get-Color $s.bg))

    foreach ($op in $s.ops) {
        $kind = [string]$op.op
        switch ($kind) {
            'fill_rect' {
                $brush = [System.Drawing.SolidBrush]::new((Get-Color $op.color))
                $g.FillRectangle($brush, [single]$op.x, [single]$op.y, [single]$op.w, [single]$op.h)
                $brush.Dispose()
            }
            'round_rect' {
                $path = New-RoundPath ([single]$op.x) ([single]$op.y) ([single]$op.w) ([single]$op.h) ([single]$op.r)
                if ($null -ne $op.fill) {
                    $brush = [System.Drawing.SolidBrush]::new((Get-Color $op.fill))
                    $g.FillPath($brush, $path)
                    $brush.Dispose()
                }
                if ($null -ne $op.outline) {
                    $pen = New-RoundPen $op.outline ([double]$op.width)
                    $g.DrawPath($pen, $path)
                    $pen.Dispose()
                }
                $path.Dispose()
            }
            'ellipse' {
                if ($null -ne $op.fill) {
                    $brush = [System.Drawing.SolidBrush]::new((Get-Color $op.fill))
                    $g.FillEllipse($brush, [single]$op.x, [single]$op.y, [single]$op.w, [single]$op.h)
                    $brush.Dispose()
                }
                if ($null -ne $op.outline) {
                    $pen = New-RoundPen $op.outline ([double]$op.width)
                    $g.DrawEllipse($pen, [single]$op.x, [single]$op.y, [single]$op.w, [single]$op.h)
                    $pen.Dispose()
                }
            }
            'line' {
                $pen = New-RoundPen $op.color ([double]$op.width)
                $g.DrawLine($pen, [single]$op.x1, [single]$op.y1, [single]$op.x2, [single]$op.y2)
                $pen.Dispose()
            }
            'polyline' {
                $pts = Get-Points $op.points
                $pen = New-RoundPen $op.color ([double]$op.width)
                $g.DrawLines($pen, $pts)
                $pen.Dispose()
            }
            'polygon' {
                $pts = Get-Points $op.points
                $brush = [System.Drawing.SolidBrush]::new((Get-Color $op.color))
                $g.FillPolygon($brush, $pts)
                $brush.Dispose()
            }
            'text' {
                $font = Get-Font $fonts ([string]$op.font) ([double]$op.size) ([bool]$op.bold)
                $brush = [System.Drawing.SolidBrush]::new((Get-Color $op.color))
                $sf = [System.Drawing.StringFormat]::new([System.Drawing.StringFormat]::GenericTypographic)
                $sf.FormatFlags = [System.Drawing.StringFormatFlags]'NoWrap, NoClip, MeasureTrailingSpaces'
                $sf.Trimming = [System.Drawing.StringTrimming]::None
                $sf.LineAlignment = [System.Drawing.StringAlignment]::Center
                $al = [string]$op.align
                if ($al -eq 'center') {
                    $sf.Alignment = [System.Drawing.StringAlignment]::Center
                } elseif ($al -eq 'right') {
                    $sf.Alignment = [System.Drawing.StringAlignment]::Far
                } else {
                    $sf.Alignment = [System.Drawing.StringAlignment]::Near
                }
                $rect = [System.Drawing.RectangleF]::new([single]$op.x, [single]$op.y, [single]$op.w, [single]$op.h)
                $g.DrawString([string]$op.text, $font, $brush, $rect, $sf)
                $sf.Dispose()
                $brush.Dispose()
            }
            'noise' {
                $g.Flush()
                [long]$st = [long]$op.seed
                $cnt = [int]$op.count
                $lo = [int]$op.lo
                [long]$span = [long]([int]$op.hi - $lo + 1)
                [long]$mod = 2147483647
                for ($i = 0; $i -lt $cnt; $i++) {
                    $st = ($st * 48271) % $mod
                    $px = [int]($st % $W)
                    $st = ($st * 48271) % $mod
                    $py = [int]($st % $H)
                    $st = ($st * 48271) % $mod
                    $v = $lo + [int]($st % $span)
                    $bmp.SetPixel($px, $py, [System.Drawing.Color]::FromArgb(255, $v, $v, $v))
                }
            }
            'rotate' {
                $g.Flush()
                $nb = New-Canvas $W $H
                $g2 = [System.Drawing.Graphics]::FromImage($nb)
                $g2.Clear((Get-Color $op.bg))
                $g2.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBilinear
                $g2.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::Half
                $g2.TranslateTransform([single]($W / 2.0), [single]($H / 2.0))
                $g2.RotateTransform([single]$op.deg)
                $g2.TranslateTransform([single](-$W / 2.0), [single](-$H / 2.0))
                $ia = [System.Drawing.Imaging.ImageAttributes]::new()
                $ia.SetWrapMode([System.Drawing.Drawing2D.WrapMode]::TileFlipXY)
                $g2.DrawImage($bmp, [System.Drawing.Rectangle]::new(0, 0, $W, $H), 0, 0, $W, $H, [System.Drawing.GraphicsUnit]::Pixel, $ia)
                $ia.Dispose()
                $g2.Dispose()
                $g.Dispose()
                $bmp.Dispose()
                $bmp = $nb
                $g = New-Gfx $bmp $hint
            }
            default {
                throw ('unknown op: ' + $kind)
            }
        }
    }

    $g.Flush()
    $g.Dispose()
    $g = $null
    $fmt = [string]$s.format
    if ($fmt -eq 'jpeg') {
        $codec = $null
        foreach ($ci in [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders()) {
            if ($ci.MimeType -eq 'image/jpeg') { $codec = $ci }
        }
        if ($null -eq $codec) { throw 'JPEG encoder not found' }
        $eps = [System.Drawing.Imaging.EncoderParameters]::new(1)
        $eps.Param[0] = [System.Drawing.Imaging.EncoderParameter]::new([System.Drawing.Imaging.Encoder]::Quality, [long]$s.quality)
        $bmp.Save($Out, $codec, $eps)
        $eps.Dispose()
    } else {
        $imf = $null
        if ($fmt -eq 'png') {
            $imf = [System.Drawing.Imaging.ImageFormat]::Png
        } elseif ($fmt -eq 'bmp') {
            $imf = [System.Drawing.Imaging.ImageFormat]::Bmp
        } elseif ($fmt -eq 'gif') {
            $imf = [System.Drawing.Imaging.ImageFormat]::Gif
        } elseif ($fmt -eq 'tiff') {
            $imf = [System.Drawing.Imaging.ImageFormat]::Tiff
        }
        if ($null -eq $imf) { throw ('unsupported format: ' + $fmt) }
        $bmp.Save($Out, $imf)
    }
} catch {
    [Console]::Error.WriteLine('FMTKIT-PS-ERROR: ' + $_.Exception.GetType().FullName + ': ' + $_.Exception.Message)
    [Console]::Error.WriteLine([string]$_.ScriptStackTrace)
    $code = 2
} finally {
    if ($null -ne $g) { $g.Dispose() }
    if ($null -ne $bmp) { $bmp.Dispose() }
    foreach ($f in $fonts.Values) { $f.Dispose() }
}
exit $code
"""


def powershell_script() -> str:
    """返回内置的 PowerShell 渲染脚本源码（ASCII，LF 换行）。"""
    return PS_SCRIPT


def write_powershell_script(path: str) -> str:
    """把渲染脚本写到 path（UTF-8 with BOM、CRLF 换行，PowerShell 5.1 才能正确识别编码），返回 path。"""
    data = codecs.BOM_UTF8 + PS_SCRIPT.replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-8")
    with open(path, "wb") as f:
        f.write(data)
    return path


# ---------------------------------------------------------------------------
# 后端选择
# ---------------------------------------------------------------------------

def _powershell_exe() -> Optional[str]:
    env = os.environ.get("FMTKIT_POWERSHELL")
    if env:
        return env if (os.path.isfile(env) or shutil.which(env)) else None
    if os.name != "nt":
        return None
    exe = shutil.which("powershell.exe") or shutil.which("powershell")
    if exe:
        return exe
    cand = os.path.join(os.environ.get("SystemRoot", r"C:\Windows"), "System32", "WindowsPowerShell", "v1.0",
                        "powershell.exe")
    return cand if os.path.isfile(cand) else None


def backend_available() -> bool:
    """PowerShell/GDI+ 后端是否可用（Windows 上找到 powershell.exe 即为 True；可用环境变量
    FMTKIT_POWERSHELL 指定可执行文件）。只检测存在性，渲染失败时 backend="auto" 会自动回退到纯 Python。"""
    return _powershell_exe() is not None


def _choose_backend(backend: str) -> str:
    b = (backend or "auto").lower()
    if b == "auto":
        b = os.environ.get("FMTKIT_IMAGES_BACKEND", "auto").lower()
    if b == "auto":
        return "powershell" if (backend_available() and _PS_FAILED is None) else "python"
    if b in ("powershell", "ps", "gdi", "gdi+"):
        if not backend_available():
            raise RuntimeError("PowerShell 后端不可用（未找到 powershell.exe）")
        return "powershell"
    if b == "python":
        return "python"
    raise ValueError("backend 只能是 auto / powershell / python：%r" % backend)


# ---------------------------------------------------------------------------
# 绘制指令（Scene）
# ---------------------------------------------------------------------------

def _num(v):
    if isinstance(v, bool):
        return v
    if isinstance(v, int):
        return v
    f = round(float(v), 2)
    return int(f) if f == int(f) else f


def _rgba(c) -> Optional[list]:
    if c is None:
        return None
    if isinstance(c, str):
        h = c.lstrip("#")
        if len(h) == 6:
            return [int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), 255]
        if len(h) == 8:
            return [int(h[2:4], 16), int(h[4:6], 16), int(h[6:8], 16), int(h[0:2], 16)]
        raise ValueError("颜色格式：#RRGGBB 或 #AARRGGBB")
    c = [int(v) for v in c]
    if len(c) == 3:
        c.append(255)
    if len(c) != 4 or not all(0 <= v <= 255 for v in c):
        raise ValueError("颜色必须是 (r,g,b) 或 (r,g,b,a)")
    return c


def _lh(size: float, factor: float = 1.5) -> int:
    return int(round(size * factor))


class Scene:
    """与后端无关的绘制指令列表 + 实际绘制的 OCR 文字行。

    sc = Scene(400, 200, bg=(255,255,255))
    sc.text(10, 10, "Hello 你好", font=FONT_YAHEI, size=18, color=(0,0,0)); sc.ocr("Hello 你好")
    art = render_scene(sc, fmt="png")
    """

    def __init__(self, width: int, height: int, bg=(255, 255, 255)):
        self.width = int(math.ceil(width))
        self.height = int(math.ceil(height))
        self.bg = _rgba(bg)
        self.ops: List[dict] = []
        self.ocr_lines: List[str] = []

    def _add(self, op: str, **kw) -> None:
        if set(kw) != set(OP_SCHEMA[op]):
            raise AssertionError("op %s 字段不符: %s" % (op, sorted(kw)))
        d = {"op": op}
        for k in OP_SCHEMA[op]:
            v = kw[k]
            if k in ("color", "fill", "outline", "bg"):
                v = _rgba(v)
            elif k == "points":
                v = [_num(p) for p in v]
            elif isinstance(v, (int, float)) and not isinstance(v, bool):
                v = _num(v)
            d[k] = v
        self.ops.append(d)

    def ocr(self, *lines: str) -> None:
        """登记实际绘制的文字行（空行忽略）。"""
        for ln in lines:
            ln = str(ln).rstrip()
            if ln.strip():
                self.ocr_lines.append(ln)

    # -- 图元 --
    def rect(self, x, y, w, h, color) -> None:
        self._add("fill_rect", x=x, y=y, w=w, h=h, color=color)

    def frame(self, x, y, w, h, color, width=1) -> None:
        """矩形边框（用 4 个填充矩形实现，两个后端都像素对齐）。"""
        self.rect(x, y, w, width, color)
        self.rect(x, y + h - width, w, width, color)
        self.rect(x, y + width, width, h - 2 * width, color)
        self.rect(x + w - width, y + width, width, h - 2 * width, color)

    def rrect(self, x, y, w, h, r, fill=None, outline=None, width=1) -> None:
        self._add("round_rect", x=x, y=y, w=w, h=h, r=r, fill=fill, outline=outline, width=width)

    def ellipse(self, x, y, w, h, fill=None, outline=None, width=1) -> None:
        self._add("ellipse", x=x, y=y, w=w, h=h, fill=fill, outline=outline, width=width)

    def line(self, x1, y1, x2, y2, color, width=1) -> None:
        self._add("line", x1=x1, y1=y1, x2=x2, y2=y2, color=color, width=width)

    def polyline(self, pts: Sequence, color, width=1) -> None:
        flat = [c for p in pts for c in p]
        if len(flat) >= 4:
            self._add("polyline", points=flat, color=color, width=width)

    def polygon(self, pts: Sequence, color) -> None:
        flat = [c for p in pts for c in p]
        if len(flat) >= 6:
            self._add("polygon", points=flat, color=color)

    def noise(self, seed: int, count: int, lo: int, hi: int) -> None:
        self._add("noise", seed=int(seed), count=int(count), lo=int(lo), hi=int(hi))

    def rotate(self, deg: float, bg) -> None:
        self._add("rotate", deg=deg, bg=bg)

    def text(self, x, y, s, *, font=FONT_YAHEI, size=16, color=(0, 0, 0), bold=False, h=None, w=None,
             align="left") -> float:
        """绘制一行文字（不换行），垂直居中于 [y, y+h)。返回估算宽度。

        Consolas 等等宽字体里出现的汉字/特殊符号会拆成单独的雅黑文字指令，按终端网格定位（GDI+ 的
        Consolas 没有汉字字形）。不自动登记 OCR，调用方用 ocr() 按阅读顺序登记。
        """
        s = str(s).replace("\t", "    ")
        if h is None:
            h = _lh(size)
        tw = raster.text_width(s, font, size)
        if w is None:
            w = max(tw + 1, self.width - x)
        fc = raster.font_class(font)
        special = [ch for ch in s if ord(ch) >= 0x2000 or raster._is_wide(ch)]
        if fc != "mono" or not special:
            self._add("text", x=x, y=y, w=w, h=h, text=s, font=font, size=size, bold=bool(bold),
                      color=color, align=align)
            return tw
        if align == "center":
            cx = x + (w - tw) / 2.0
        elif align == "right":
            cx = x + w - tw
        else:
            cx = x
        run, run_x = "", cx
        for ch in s:
            adv = raster.char_advance(ch, "mono", size)
            if ord(ch) >= 0x2000 or raster._is_wide(ch):
                if run:
                    self._add("text", x=run_x, y=y, w=raster.text_width(run, font, size) + 1, h=h, text=run,
                              font=font, size=size, bold=bool(bold), color=color, align="left")
                    run = ""
                self._add("text", x=cx, y=y, w=adv, h=h, text=ch, font=_CJK_FALLBACK, size=size,
                          bold=bool(bold), color=color, align="center")
                run_x = cx + adv
            else:
                if not run:
                    run_x = cx
                run += ch
            cx += adv
        if run:
            self._add("text", x=run_x, y=y, w=raster.text_width(run, font, size) + 1, h=h, text=run,
                      font=font, size=size, bold=bool(bold), color=color, align="left")
        return tw

    def spec(self, fmt: str = "png", quality: int = 90, text_hint: str = "antialias") -> dict:
        """生成与 PowerShell 端同构的指令 dict。"""
        return {"version": 1, "width": self.width, "height": self.height, "bg": self.bg, "format": fmt,
                "quality": int(quality), "text_hint": text_hint, "ops": self.ops}


# ---------------------------------------------------------------------------
# 渲染
# ---------------------------------------------------------------------------
_MAGIC = {"png": (b"\x89PNG\r\n\x1a\n",), "jpeg": (b"\xff\xd8\xff",), "bmp": (b"BM",),
          "gif": (b"GIF87a", b"GIF89a"), "tiff": (b"II*\x00", b"MM\x00*")}


def _check_magic(data: bytes, fmt: str) -> bool:
    return any(data.startswith(m) for m in _MAGIC.get(fmt, (b"",)))


def _font_subs(stdout: str) -> list:
    subs = []
    for line in stdout.splitlines():
        if not line.startswith("FONT-NAME: "):
            continue
        try:
            req, act = line[len("FONT-NAME: "):].split(" -> ", 1)
        except ValueError:
            continue
        req, act = unquote(req.strip()), unquote(act.strip())
        ok = _FONT_ALIASES.get(req.lower(), {req.lower()})
        if act.lower() not in ok:
            subs.append("%s -> %s" % (req, act))
    return sorted(set(subs))


def _render_ps(scene: Scene, fmt: str, quality: int, text_hint: str, encoder: str, subsampling: str):
    exe = _powershell_exe()
    if not exe:
        raise RuntimeError("未找到 powershell.exe")
    native = fmt in _GDI_FORMATS and encoder == "native"
    ps_fmt = fmt if native else "bmp"
    spec = scene.spec(ps_fmt, quality, text_hint)
    with tempfile.TemporaryDirectory(prefix="fmtkit_img_") as td:
        sp = os.path.join(td, "spec.json")
        ps1 = os.path.join(td, "render.ps1")
        out = os.path.join(td, "out." + ps_fmt)
        with open(sp, "w", encoding="utf-8", newline="\n") as f:
            # ensure_ascii=True：中文写成 \\uXXXX，文件本身仍是合法 UTF-8，彻底避开代码页问题
            json.dump(spec, f, ensure_ascii=True, separators=(",", ":"))
        write_powershell_script(ps1)
        flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
        r = subprocess.run([exe, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", ps1,
                            "-Spec", sp, "-Out", out], capture_output=True, timeout=_PS_TIMEOUT,
                           creationflags=flags)
        so = r.stdout.decode("utf-8", "replace")
        se = r.stderr.decode("utf-8", "replace")
        if r.returncode != 0:
            raise RuntimeError("PowerShell 渲染失败（退出码 %d）：%s %s" % (r.returncode, se.strip()[-2000:],
                                                                          so.strip()[-500:]))
        if not os.path.isfile(out):
            raise RuntimeError("PowerShell 未生成输出文件：%s" % se.strip()[-2000:])
        with open(out, "rb") as f:
            data = f.read()
    if not _check_magic(data, ps_fmt):
        raise RuntimeError("PowerShell 输出的文件头与格式 %s 不符" % ps_fmt)
    if not native:
        data = raster.encode(raster.decode_bmp(data), fmt, quality, subsampling, _TIFF_COMPRESSION)
    return data, _font_subs(so)


def render_scene(scene: Scene, fmt: str = "png", *, backend: str = "auto", path=None, quality: int = 90,
                 subsampling: str = "420", text_hint: str = "antialias", encoder: str = "native",
                 meta: Optional[dict] = None) -> Artifact:
    """渲染一个 Scene，返回 Artifact。

    fmt          png / jpg|jpeg / bmp / gif / tif|tiff / webp
    backend      "auto"（有 PowerShell 用 GDI+，失败自动回退并 warnings.warn）/ "powershell" / "python"
                 环境变量 FMTKIT_IMAGES_BACKEND 可在 backend="auto" 时覆盖
    path         给出时同时写盘
    quality      JPEG 质量（1–100）
    subsampling  纯 Python JPEG 的色度采样 "420" 或 "444"（GDI+ 的 JPEG 编码器不可调）
    text_hint    GDI+ 文字渲染："antialias"（默认）/ "cleartype" / "antialias_gridfit"
    encoder      "native"：GDI+ 后端用 GDI+ 自带编码器；"python"：GDI+ 只负责绘制（输出 BMP），
                 由 fmtkit.raster 编码（WebP 总是如此）
    meta         额外写入 Artifact.meta 的字段
    """
    global _PS_FAILED
    key = str(fmt).lower()
    if key not in _FMT:
        raise ValueError("不支持的格式 %r（可选 %s）" % (fmt, ", ".join(FORMATS)))
    cfmt, ext = _FMT[key]
    want = backend
    be = _choose_backend(backend)
    m = {"format": cfmt, "width": scene.width, "height": scene.height}
    data = None
    if be == "powershell":
        try:
            data, subs = _render_ps(scene, cfmt, quality, text_hint, encoder, subsampling)
            m.update(backend="powershell", cjk_rendered=True, font_substitutions=subs,
                     encoder="gdi+" if (cfmt in _GDI_FORMATS and encoder == "native") else "fmtkit.raster")
        except Exception as e:  # noqa: BLE001
            if (want or "auto").lower() not in ("auto",):
                raise
            _PS_FAILED = str(e)[:2000]
            warnings.warn("fmtkit.images：PowerShell 渲染失败，本进程内改用纯 Python 后端：%s" % e)
            m["powershell_error"] = _PS_FAILED
            be = "python"
    elif _PS_FAILED is not None and (want or "auto").lower() == "auto":
        m["powershell_error"] = _PS_FAILED
    if be == "python":
        cv, st = raster.render_spec(scene.spec(cfmt, quality, text_hint), aa=_PY_AA)
        data = raster.encode(cv, cfmt, quality, subsampling, _TIFF_COMPRESSION)
        ph = st["placeholders"]
        m.update(backend="python", encoder="fmtkit.raster", cjk_rendered=(ph == 0), placeholder_glyphs=ph)
        if ph:
            m["note"] = ("纯 Python 回退：内置点阵字体只含 ASCII 与少量符号，图片中的中文等 %d 个字符绘制为占位方块；"
                         "ocr_lines 仍为原文（在 Windows 上用 PowerShell/GDI+ 后端可得到真实字形）" % ph)
    lines = list(scene.ocr_lines)
    m["ocr_lines"] = lines
    if meta:
        m.update(meta)
    art = Artifact(data=data, texts=list(lines), ext=ext, meta=m)
    if path is not None:
        art.save(path)
    return art


# ---------------------------------------------------------------------------
# 排版辅助
# ---------------------------------------------------------------------------
_TOKEN_RE = re.compile(r"[\x21-\x7e\u00a0-\u1fff]+|\s+|.", re.S)


def _as_lines(lines) -> List[str]:
    if lines is None:
        return []
    if isinstance(lines, str):
        return lines.split("\n")
    out = []
    for ln in lines:
        out.extend(str(ln).split("\n"))
    return out


def wrap_text(text: str, font: str, size: float, max_width: float) -> List[str]:
    """按估算宽度折行：西文单词（连续非空白 ASCII）不拆开，汉字逐字可断；超长单词才强制拆分。"""
    if raster.text_width(text, font, size) <= max_width:
        return [text]
    out, cur, cw = [], "", 0.0
    for tok in _TOKEN_RE.findall(text):
        tw = raster.text_width(tok, font, size)
        if cw + tw <= max_width:
            cur += tok
            cw += tw
            continue
        if tok.isspace():
            out.append(cur.rstrip())
            cur, cw = "", 0.0
            continue
        if cur.strip():
            out.append(cur.rstrip())
        cur, cw = "", 0.0
        if tw <= max_width:
            cur, cw = tok, tw
            continue
        for ch in tok:  # 超长单词：逐字符拆
            a = raster.text_width(ch, font, size)
            if cw + a > max_width and cur:
                out.append(cur)
                cur, cw = "", 0.0
            cur += ch
            cw += a
    if cur.strip() or not out:
        out.append(cur.rstrip())
    return out


def _mix(a, b, t: float) -> tuple:
    return tuple(int(round(a[i] + (b[i] - a[i]) * t)) for i in range(3))


def _stable_hash(s: str) -> int:
    h = 2166136261
    for ch in s.encode("utf-8"):
        h = ((h ^ ch) * 16777619) & 0xFFFFFFFF
    return h


def _finish(sc: Scene, fmt, backend, path, quality, subsampling, text_hint, encoder, meta=None) -> Artifact:
    return render_scene(sc, fmt, backend=backend, path=path, quality=quality, subsampling=subsampling,
                        text_hint=text_hint, encoder=encoder, meta=meta)


def _marker(sc: Scene, x, y, color, size=11, align="left", w=None, font=FONT_YAHEI) -> None:
    sc.text(x, y, TEST_MARKER, font=font, size=size, color=color, h=_lh(size, 1.4), w=w, align=align)


# ---------------------------------------------------------------------------
# 1. 多行文字图片
# ---------------------------------------------------------------------------

def render_text(lines, fmt: str = "png", width: Optional[int] = None, font: str = FONT_YAHEI, size: float = 20,
                fg=(0, 0, 0), bg=(255, 255, 255), backend: str = "auto", path=None, *,
                padding: Optional[int] = None, line_spacing: float = 1.5, wrap: bool = True, align: str = "left",
                bold: bool = False, marker: bool = True, height: Optional[int] = None, quality: int = 90,
                subsampling: str = "420", text_hint: str = "antialias", encoder: str = "native") -> Artifact:
    """把多行文字渲染成图片。

    lines         str（按 \\n 分行）或字符串列表
    fmt           png / jpg / bmp / gif / tif / webp
    width         图片宽度（像素）；None 时按最长行自动；给定时超宽行自动折行（wrap=True）
    font          字体名：Microsoft YaHei（默认）/ SimSun / SimHei / Consolas
    size          字号（像素，em 高）
    fg, bg        前景 / 背景色，(r,g,b) 或 "#RRGGBB"
    backend       "auto" / "powershell" / "python"
    path          给出时同时写盘
    padding       四周留白，默认 = 字号
    line_spacing  行高 = 字号 × line_spacing
    align         left / center / right
    marker        在底部画一行小号 TEST_MARKER（并计入 ocr_lines）
    height        指定高度（不足时按内容自动加高）
    返回 Artifact，meta["ocr_lines"] 为实际绘制的行（不含空行）。
    """
    pad = int(round(size)) if padding is None else int(padding)
    src = _as_lines(lines)
    if width is None:
        cw = max([raster.text_width(s, font, size) for s in src] + [size * 2])
        width = int(math.ceil(cw + 2 * pad))
        drawn = src
    else:
        maxw = width - 2 * pad
        drawn = []
        for s in src:
            drawn.extend(wrap_text(s, font, size, maxw) if wrap else [s])
    lh = _lh(size, line_spacing)
    msz = max(10, int(round(size * 0.55)))
    mh = _lh(msz, 1.6) if marker else 0
    h = 2 * pad + lh * len(drawn) + mh
    if height:
        h = max(h, int(height))
    sc = Scene(width, h, bg)
    y = pad
    for s in drawn:
        sc.text(pad, y, s, font=font, size=size, color=fg, bold=bold, h=lh, w=width - 2 * pad, align=align)
        sc.ocr(s)
        y += lh
    if marker:
        _marker(sc, pad, h - pad // 2 - mh, _mix(_rgba(fg), _rgba(bg), 0.55), msz, w=width - 2 * pad,
                align="right" if align != "right" else "left")
        sc.ocr(TEST_MARKER)
    return _finish(sc, fmt, backend, path, quality, subsampling, text_hint, encoder, {"kind": "text"})


# ---------------------------------------------------------------------------
# 2. 终端窗口截图
# ---------------------------------------------------------------------------
_THEMES = {
    "windows": {"bg": (12, 12, 12), "fg": (204, 204, 204), "bar": (32, 32, 32), "tab": (12, 12, 12),
                "title": (235, 235, 235), "prompt": (204, 204, 204), "cmd": (249, 241, 165),
                "param": (118, 118, 118), "str": (58, 150, 221), "arg": (230, 230, 230),
                "default_title": "Windows PowerShell"},
    "cmd": {"bg": (12, 12, 12), "fg": (204, 204, 204), "bar": (255, 255, 255), "tab": (255, 255, 255),
            "title": (30, 30, 30), "prompt": (204, 204, 204), "cmd": (204, 204, 204), "param": (204, 204, 204),
            "str": (204, 204, 204), "arg": (204, 204, 204),
            "default_title": "管理员: C:\\Windows\\system32\\cmd.exe"},
    "linux": {"bg": (48, 10, 36), "fg": (238, 238, 236), "bar": (45, 45, 45), "tab": (45, 45, 45),
              "title": (230, 230, 230), "prompt": (138, 226, 52), "path": (114, 159, 207),
              "cmd": (255, 255, 255), "param": (255, 255, 255), "str": (255, 255, 255), "arg": (255, 255, 255),
              "default_title": "root@server: ~"},
}
_CMD_TOKEN_RE = re.compile(r"\"[^\"]*\"|'[^']*'|\s+|[^\s\"']+")


def _prompt_runs(prompt: str, th: dict, theme: str) -> list:
    if theme == "linux":
        m = re.match(r"^(\S+@[^:\s]+)(:)([^$#]*)([$#]\s?)$", prompt)
        if m:
            return [(m.group(1), th["prompt"], True), (m.group(2), th["fg"], False),
                    (m.group(3), th["path"], True), (m.group(4), th["fg"], False)]
        return [(prompt, th["prompt"], True)]
    return [(prompt, th["prompt"], False)]


def _command_runs(cmd: str, th: dict) -> list:
    runs = []
    first = True
    for tok in _CMD_TOKEN_RE.findall(cmd):
        if tok.isspace():
            runs.append((tok, th["arg"], False))
        elif first:
            runs.append((tok, th["cmd"], False))
            first = False
        elif tok[:1] in "\"'":
            runs.append((tok, th["str"], False))
        elif tok.startswith("-") and len(tok) > 1 and not tok[1:2].isdigit():
            runs.append((tok, th["param"], False))
        else:
            runs.append((tok, th["arg"], False))
    return runs


def _wrap_runs(runs: list, font: str, size: float, maxw: float) -> list:
    """把一行（若干着色片段）按终端宽度硬折行。返回 [[(text, color, bold), ...], ...]。"""
    rows, cur, cw = [], [], 0.0
    fc = raster.font_class(font)
    for text, color, bold in runs:
        buf = ""
        for ch in text:
            a = raster.char_advance(ch, fc, size)
            if cw + a > maxw + 0.01 and (cur or buf):
                if buf:
                    cur.append((buf, color, bold))
                rows.append(cur)
                cur, buf, cw = [], "", 0.0
            buf += ch
            cw += a
        if buf:
            cur.append((buf, color, bold))
    rows.append(cur)
    return rows


def terminal_screenshot(content, title: Optional[str] = None, fmt: str = "png", *, theme: str = "windows",
                        width: int = 1000, size: float = 15, min_rows: int = 12, show_cursor: bool = True,
                        backend: str = "auto", path=None, marker: bool = True, quality: int = 90,
                        subsampling: str = "420", text_hint: str = "antialias",
                        encoder: str = "native") -> Artifact:
    """终端窗口截图：深色背景、Consolas 等宽字体、命令提示符、命令高亮、窗口标题栏、光标。

    content   字符串列表（每项一行原样输出），或 [(prompt, command, output_lines), ...]
              （output_lines 可为 str 或列表；command 为 None 时只画提示符）；两种可混用。
              若最后一项是三元组且 show_cursor，会再画一行空提示符和光标。
    title     窗口标题（默认按主题："Windows PowerShell" / "管理员: C:\\Windows\\system32\\cmd.exe" / "root@server: ~"）
    theme     "windows"（Windows Terminal + PowerShell 配色）/ "cmd"（经典控制台）/ "linux"（GNOME Terminal）
    width     图片宽度；超宽行按终端规则硬折行（每个折行段在 ocr_lines 中是独立一行）
    size      字号（像素）
    min_rows  最少显示行数（不足补空行，更像真实窗口）
    marker    在窗口右下角画暗色 TEST_MARKER
    """
    th = _THEMES[theme]
    title = th["default_title"] if title is None else title
    font = FONT_CONSOLAS
    pad = 12
    lh = _lh(size, 1.35)
    maxw = width - 2 * pad - 14
    logical: list = []   # (runs, ocr_text)
    last_prompt = None
    for item in content:
        if isinstance(item, (tuple, list)):
            prompt, cmd, outs = (list(item) + [None, None])[:3]
            prompt = "" if prompt is None else str(prompt)
            last_prompt = prompt
            runs = _prompt_runs(prompt, th, theme)
            if cmd is not None:
                sep = "" if (not prompt or prompt.endswith(" ")) else " "
                runs = runs + ([(sep, th["arg"], False)] if sep else []) + _command_runs(str(cmd), th)
            logical.append(runs)
            for o in _as_lines(outs) if outs is not None else []:
                logical.append([(o, th["fg"], False)])
        else:
            for o in _as_lines(item):
                logical.append([(o, th["fg"], False)])
    if show_cursor and content and isinstance(content[-1], (tuple, list)) and last_prompt is not None:
        logical.append(_prompt_runs(last_prompt, th, theme))
    rows = []
    for runs in logical:
        rows.extend(_wrap_runs(runs, font, size, maxw))
    bar_h = 34
    nrows = max(len(rows), min_rows)
    H = bar_h + pad + nrows * lh + pad + (16 if marker else 0)
    sc = Scene(width, H, th["bg"])
    # 标题栏
    sc.rect(0, 0, width, bar_h, th["bar"])
    tsize = 12.5
    if theme == "windows":
        tw = min(raster.text_width(title, FONT_YAHEI, tsize) + 70, width * 0.5)
        sc.rrect(8, 6, tw, bar_h - 6 + 8, 7, fill=th["tab"])
        sc.rect(8, bar_h, tw, 2, th["tab"])
        sc.rrect(18, 13, 16, 13, 2, fill=(1, 36, 86))
        sc.polyline([(21, 16), (25, 19.5), (21, 23)], (240, 240, 240), 1.4)
        sc.line(27, 23, 31, 23, (240, 240, 240), 1.4)
        sc.text(42, 6, title, font=FONT_YAHEI, size=tsize, color=th["title"], h=bar_h - 6)
        sc.line(tw + 24, 13, tw + 24, 27, (200, 200, 200), 1.2)
        sc.line(tw + 17, 20, tw + 31, 20, (200, 200, 200), 1.2)
        bx = width - 138
        sc.line(bx + 18, 18, bx + 28, 18, (220, 220, 220), 1)
        sc.frame(bx + 64, 13, 10, 10, (220, 220, 220), 1)
        sc.line(bx + 110, 13, bx + 120, 23, (220, 220, 220), 1.2)
        sc.line(bx + 120, 13, bx + 110, 23, (220, 220, 220), 1.2)
    elif theme == "cmd":
        sc.rect(0, bar_h - 1, width, 1, (210, 210, 210))
        sc.rect(12, 10, 16, 14, (30, 30, 30))
        sc.line(15, 14, 18, 17, (220, 220, 220), 1)
        sc.line(19, 21, 24, 21, (220, 220, 220), 1)
        sc.text(36, 0, title, font=FONT_YAHEI, size=tsize, color=th["title"], h=bar_h)
        bx = width - 138
        sc.line(bx + 18, 18, bx + 28, 18, (60, 60, 60), 1)
        sc.frame(bx + 64, 13, 10, 10, (60, 60, 60), 1)
        sc.line(bx + 110, 13, bx + 120, 23, (60, 60, 60), 1.2)
        sc.line(bx + 120, 13, bx + 110, 23, (60, 60, 60), 1.2)
    else:
        for i, c in enumerate(((255, 95, 87), (254, 188, 46), (40, 200, 64))):
            sc.ellipse(14 + i * 20, 11, 12, 12, fill=c)
        sc.text(0, 0, title, font=FONT_YAHEI, size=tsize, color=th["title"], h=bar_h, w=width, align="center")
    sc.ocr(title)
    # 正文
    y = bar_h + pad
    x0 = pad
    for row in rows:
        cx = x0
        for text, color, bold in row:
            cx += sc.text(cx, y, text, font=font, size=size, color=color, bold=bold, h=lh)
        sc.ocr("".join(t for t, _, _ in row))
        last_x = cx
        y += lh
    if show_cursor and rows:
        cy = bar_h + pad + (len(rows) - 1) * lh
        cwid = 0.55 * size
        if theme == "windows":
            sc.rect(last_x + 1, cy + lh * 0.15, 2, lh * 0.7, th["fg"])
        elif theme == "cmd":
            sc.rect(last_x, cy + lh * 0.78, cwid, max(2, size * 0.12), th["fg"])
        else:
            sc.rect(last_x, cy + lh * 0.12, cwid, lh * 0.76, th["fg"])
    # 滚动条
    sc.rect(width - 10, bar_h + 4, 4, max(30, (H - bar_h) * 0.35), (90, 90, 90) if theme != "cmd" else (120, 120, 120))
    if marker:
        _marker(sc, 0, H - 20, _mix(th["fg"], th["bg"], 0.7), 10, align="right", w=width - 18)
        sc.ocr(TEST_MARKER)
    return _finish(sc, fmt, backend, path, quality, subsampling, text_hint, encoder,
                   {"kind": "terminal", "theme": theme})


# ---------------------------------------------------------------------------
# 3. 登录界面截图
# ---------------------------------------------------------------------------

def login_screen(system_name: str, username: str, password: str = "", password_masked: bool = True,
                 url: Optional[str] = None, fmt: str = "png", *, subtitle: Optional[str] = None,
                 org: Optional[str] = None, footer: Optional[str] = None, captcha: Optional[str] = None,
                 remember: bool = True, error: Optional[str] = None, button: str = "登 录",
                 tab_title: Optional[str] = None, width: int = 1100, height: int = 660, dt=None,
                 backend: str = "auto", path=None, marker: bool = True, quality: int = 90,
                 subsampling: str = "420", text_hint: str = "antialias", encoder: str = "native") -> Artifact:
    """登录界面截图（浏览器地址栏 + 左侧品牌区 + 右侧登录卡片：用户名/密码框、验证码、记住密码、按钮）。

    system_name      系统名称（大标题）
    username         用户名框中的文字
    password         密码；password_masked=True 时显示为 ●（个数同长度），False 时显示明文（便于埋设口令）
    url              给出时画浏览器标签页与地址栏（如 "https://oa.example.com/login"）；只有以 https:// 开头的地址才在
                     地址栏前画安全锁，http:// 与其他写法不画（旧版对任何 url 都画锁）
    subtitle         品牌区副标题
    org / footer     页脚：footer 优先；否则 "Copyright © {年} {org} 版权所有"。两者都给出时页脚写 footer，
                     org 画在品牌区系统名称上方（两者都计入 ocr_lines）
    captcha          给出时画验证码输入框与验证码图片（图片中的字符计入 ocr_lines）
    remember         "记住密码"复选框是否勾选
    error            登录错误提示（红字）
    button           按钮文字
    tab_title        浏览器标签页标题（默认 = system_name）
    dt               年份来源（默认 DEFAULT_DT）
    """
    dt = dt or DEFAULT_DT
    W = width
    blue = (37, 99, 235)
    top = 84 if url else 0
    rows_h = 40 + 26 + 44 + 18 + 26 + 44 + 18 + (88 if captcha else 0) + 28 + (26 if error else 0) + 46
    ch = 62 + rows_h + 40
    height = max(int(height), top + ch + 140)
    sc = Scene(W, height, (236, 242, 250))
    if url:
        sc.rect(0, 0, W, 40, (222, 225, 230))
        tt = tab_title if tab_title is not None else system_name
        sc.rrect(10, 7, 260, 40, 9, fill=(255, 255, 255))
        sc.ellipse(22, 16, 16, 16, fill=blue)
        sc.text(46, 7, tt, font=FONT_YAHEI, size=12.5, color=(60, 64, 67), h=33, w=200)
        sc.line(250, 19, 258, 27, (95, 99, 104), 1.2)
        sc.line(258, 19, 250, 27, (95, 99, 104), 1.2)
        sc.rect(0, 40, W, 44, (255, 255, 255))
        sc.polyline([(26, 55), (19, 62), (26, 69)], (95, 99, 104), 1.6)
        sc.line(19, 62, 34, 62, (95, 99, 104), 1.6)
        sc.polyline([(52, 55), (59, 62), (52, 69)], (180, 182, 186), 1.6)
        sc.ellipse(76, 55, 14, 14, outline=(95, 99, 104), width=1.6)
        sc.rrect(104, 47, W - 160, 30, 15, fill=(241, 243, 244))
        if url.lower().startswith("https://"):      # 只有 https 才画锁；http 地址栏没有安全锁（文字位置不变）
            sc.rrect(120, 59, 10, 8, 1, fill=(95, 99, 104))
            sc.rrect(121.5, 54, 7, 8, 3, outline=(95, 99, 104), width=1.4)
        sc.text(140, 47, url, font=FONT_YAHEI, size=14, color=(32, 33, 36), h=30, w=W - 220)
        sc.rect(0, 83, W, 1, (218, 220, 224))
        sc.ocr(tt)
        sc.ocr(url)
    ph = height - top
    # 左侧品牌区（竖向渐变）
    lw = int(W * 0.5)
    bands = 24
    for i in range(bands):
        c = _mix((22, 78, 190), (45, 130, 240), i / (bands - 1))
        sc.rect(0, top + ph * i / bands, lw, ph / bands + 1, c)
    sc.ellipse(lw - 260, top + ph - 220, 380, 380, fill=(255, 255, 255, 18))
    sc.ellipse(-90, top - 60, 260, 260, fill=(255, 255, 255, 14))
    ty = top + ph * 0.34
    if org and footer is not None:
        # 页脚已由 footer 占用：单位名称画在品牌区系统名称上方（常见的"单位名 + 系统名"抬头）
        sc.text(66, ty - 42, org, font=FONT_YAHEI, size=17, color=(225, 236, 252), h=30, w=lw - 90)
        sc.ocr(org)
    sc.text(64, ty, system_name, font=FONT_YAHEI, size=30, bold=True, color=(255, 255, 255), h=48, w=lw - 90)
    sc.ocr(system_name)
    if subtitle:
        sc.text(66, ty + 56, subtitle, font=FONT_YAHEI, size=16, color=(210, 226, 252), h=28, w=lw - 90)
        sc.ocr(subtitle)
    sc.rect(66, ty + 96, 46, 3, (255, 255, 255, 200))
    # 右侧卡片
    cw = min(420, int(W * 0.38))
    cx = lw + (W - lw - cw) / 2.0
    cy = top + max(30, (ph - ch - 80) / 2.0)
    sc.rrect(cx + 2, cy + 6, cw, ch, 10, fill=(20, 40, 80, 28))
    sc.rrect(cx, cy, cw, ch, 10, fill=(255, 255, 255))
    ix, iw = cx + 36, cw - 72
    y = cy + 28
    tw1 = sc.text(ix, y, "账号登录", font=FONT_YAHEI, size=19, bold=True, color=(31, 35, 41), h=34)
    sc.text(ix + tw1 + 28, y, "扫码登录", font=FONT_YAHEI, size=17, color=(140, 145, 155), h=34)
    sc.rect(ix, y + 38, tw1, 3, blue)
    sc.rect(ix, y + 41, iw, 1, (232, 234, 238))
    sc.ocr("账号登录 扫码登录")
    y += 62
    lab = (96, 100, 108)
    txt = (31, 35, 41)
    sc.text(ix, y, "用户名", font=FONT_YAHEI, size=14, color=lab, h=22)
    sc.ocr("用户名")
    y += 26
    sc.rrect(ix, y, iw, 42, 4, fill=(255, 255, 255), outline=(208, 213, 222), width=1)
    sc.ellipse(ix + 13, y + 11, 9, 9, outline=(150, 155, 165), width=1.4)
    sc.polygon([(ix + 10, y + 32), (ix + 12, y + 24), (ix + 17.5, y + 22), (ix + 23, y + 24), (ix + 25, y + 32)],
               (150, 155, 165))
    if username:
        sc.text(ix + 34, y, username, font=FONT_YAHEI, size=15, color=txt, h=42, w=iw - 44)
        sc.ocr(username)
    else:
        sc.text(ix + 34, y, "请输入用户名", font=FONT_YAHEI, size=15, color=(168, 171, 178), h=42, w=iw - 44)
        sc.ocr("请输入用户名")
    y += 44 + 18
    sc.text(ix, y, "密码", font=FONT_YAHEI, size=14, color=lab, h=22)
    sc.ocr("密码")
    y += 26
    sc.rrect(ix, y, iw, 42, 4, fill=(255, 255, 255), outline=(64, 128, 255) if password else (208, 213, 222),
             width=1)
    sc.rrect(ix + 12, y + 19, 13, 11, 2, fill=(150, 155, 165))
    sc.rrect(ix + 14.5, y + 12, 8, 10, 4, outline=(150, 155, 165), width=1.6)
    if password:
        shown = ("●" * len(password)) if password_masked else password
        sc.text(ix + 34, y, shown, font=FONT_YAHEI, size=13 if password_masked else 15, color=txt, h=42,
                w=iw - 70)
        sc.ocr(shown)
    else:
        sc.text(ix + 34, y, "请输入密码", font=FONT_YAHEI, size=15, color=(168, 171, 178), h=42, w=iw - 70)
        sc.ocr("请输入密码")
    ex = ix + iw - 30
    sc.ellipse(ex, y + 15, 18, 11, outline=(150, 155, 165), width=1.4)
    sc.ellipse(ex + 6, y + 17.5, 6, 6, fill=(150, 155, 165))
    if password_masked:
        sc.line(ex + 1, y + 29, ex + 17, y + 12, (150, 155, 165), 1.4)
    y += 44 + 18
    if captcha:
        sc.text(ix, y, "验证码", font=FONT_YAHEI, size=14, color=lab, h=22)
        sc.ocr("验证码")
        y += 26
        bw_ = iw - 130
        sc.rrect(ix, y, bw_, 42, 4, fill=(255, 255, 255), outline=(208, 213, 222), width=1)
        sc.text(ix + 12, y, "请输入验证码", font=FONT_YAHEI, size=15, color=(168, 171, 178), h=42, w=bw_ - 20)
        gx = ix + bw_ + 12
        sc.rrect(gx, y, 118, 42, 4, fill=(238, 244, 236))
        hsh = _stable_hash(captcha)
        for k in range(3):
            sc.line(gx + 4, y + 8 + ((hsh >> (k * 3)) & 7) * 4, gx + 114, y + 34 - ((hsh >> (k * 3 + 9)) & 7) * 3,
                    _mix((120, 160, 90), (90, 120, 200), k / 2.0), 1.2)
        ccols = [(196, 60, 60), (40, 120, 60), (40, 80, 180), (150, 70, 160), (190, 120, 30)]
        n = max(1, len(captcha))
        step = 100.0 / n
        for k, chh in enumerate(captcha):
            sc.text(gx + 9 + k * step, y + (((hsh >> k) & 3) - 1.5) * 2, chh, font=FONT_YAHEI, size=24, bold=True,
                    color=ccols[(hsh >> (k * 2)) % len(ccols)], h=42, w=step, align="center")
        sc.ocr("请输入验证码 " + captcha)
        y += 44 + 18
    sc.rrect(ix, y + 4, 14, 14, 2, fill=blue if remember else (255, 255, 255),
             outline=None if remember else (190, 195, 205), width=1)
    if remember:
        sc.polyline([(ix + 3, y + 11), (ix + 6, y + 14.5), (ix + 11.5, y + 7.5)], (255, 255, 255), 1.6)
    sc.text(ix + 22, y, "记住密码", font=FONT_YAHEI, size=14, color=(96, 100, 108), h=22)
    sc.text(ix, y, "忘记密码？", font=FONT_YAHEI, size=14, color=(64, 128, 255), h=22, w=iw, align="right")
    sc.ocr("记住密码 忘记密码？")
    y += 28
    if error:
        sc.text(ix, y, error, font=FONT_YAHEI, size=13, color=(229, 72, 77), h=22, w=iw)
        sc.ocr(error)
        y += 26
    sc.rrect(ix, y + 4, iw, 44, 4, fill=blue)
    sc.text(ix, y + 4, button, font=FONT_YAHEI, size=17, bold=True, color=(255, 255, 255), h=44, w=iw,
            align="center")
    sc.ocr(button)
    # 页脚
    ft = footer if footer is not None else ("Copyright © %d %s 版权所有" % (dt.year, org) if org else None)
    if ft:
        sc.text(lw, height - 54, ft, font=FONT_YAHEI, size=12.5, color=(130, 138, 150), h=22, w=W - lw,
                align="center")
        sc.ocr(ft)
    if marker:
        _marker(sc, lw, height - 30, (160, 168, 180), 11, align="center", w=W - lw)
        sc.ocr(TEST_MARKER)
    return _finish(sc, fmt, backend, path, quality, subsampling, text_hint, encoder,
                   {"kind": "login", "password_masked": bool(password_masked)})


# ---------------------------------------------------------------------------
# 4. 表格截图
# ---------------------------------------------------------------------------
_NUM_RE = re.compile(r"^[-+]?[¥$€]?[\d,]+(\.\d+)?%?$")


def _col_letter(i: int) -> str:
    s = ""
    i += 1
    while i:
        i, r = divmod(i - 1, 26)
        s = chr(65 + r) + s
    return s


def table_screenshot(rows, title: Optional[str] = None, fmt: str = "png", *, header: bool = True,
                     style: str = "web", font: str = FONT_YAHEI, size: float = 14, zebra: bool = True,
                     footer: Optional[str] = None, filename: str = "工作簿1.xlsx", sheet_name: str = "Sheet1",
                     min_width: int = 0, backend: str = "auto", path=None, marker: bool = True,
                     quality: int = 90, subsampling: str = "420", text_hint: str = "antialias",
                     encoder: str = "native") -> Artifact:
    """表格截图。

    rows        二维列表（第一行为表头，header=False 时不加粗/不着色）
    title       style="web" 时为表格上方标题；style="excel" 时不用（窗口标题为 "{filename} - Excel"）
    style       "web"（后台管理页面表格）或 "excel"（Excel 窗口：功能区、编辑栏、列标/行号、工作表标签、状态栏）
    footer      web 风格表格下方的一行说明（如 "共 128 条  第 1/13 页"）
    filename / sheet_name   excel 风格的文件名与工作表名
    数值样式（如 1,234.50、98%）的单元格右对齐。
    ocr_lines：标题、各行单元格以空格连接（excel 风格含功能区、编辑栏、列标行、行号）。
    """
    rows = [[("" if c is None else str(c)) for c in r] for r in rows]
    ncol = max((len(r) for r in rows), default=1)
    rows = [r + [""] * (ncol - len(r)) for r in rows]
    cp = 12
    colw = []
    for j in range(ncol):
        mw = 40.0
        for i, r in enumerate(rows):
            mw = max(mw, raster.text_width(r[j], font, size) * (1.06 if (header and i == 0) else 1.0))
        colw.append(int(math.ceil(mw + 2 * cp)))
    rh = _lh(size, 2.2)
    if style == "excel":
        return _table_excel(rows, colw, rh, font, size, header, filename, sheet_name, min_width, fmt, backend, path,
                            marker, quality, subsampling, text_hint, encoder)
    pad = 24
    tw = sum(colw)
    W = max(tw + 2 * pad, min_width, int(raster.text_width(title or "", font, size * 1.3)) + 2 * pad)
    th = 46 if title else 0
    fh = 34 if footer else 0
    mh = 24 if marker else 0
    H = pad + th + rh * len(rows) + fh + mh + pad
    sc = Scene(W, H, (255, 255, 255))
    y = pad
    if title:
        sc.text(pad, y, title, font=font, size=size * 1.3, bold=True, color=(31, 35, 41), h=34)
        sc.ocr(title)
        y += th
    grid = (224, 228, 235)
    x0 = pad
    for i, r in enumerate(rows):
        if header and i == 0:
            sc.rect(x0, y, tw, rh, (242, 245, 250))
        elif zebra and i % 2 == 0:
            sc.rect(x0, y, tw, rh, (250, 251, 253))
        cx = x0
        for j, cell in enumerate(r):
            hd = header and i == 0
            right = (not hd) and bool(_NUM_RE.match(cell.strip()))
            sc.text(cx + cp, y, cell, font=font, size=size, bold=hd, color=(31, 35, 41) if hd else (64, 68, 76),
                    h=rh, w=colw[j] - 2 * cp, align="right" if right else "left")
            cx += colw[j]
        sc.ocr(" ".join(c for c in r if c.strip()))
        sc.rect(x0, y + rh - 1, tw, 1, grid)
        y += rh
    ytop = pad + th
    sc.rect(x0, ytop, tw, 1, grid)
    cx = x0
    for j in range(ncol + 1):
        sc.rect(cx if j < ncol else x0 + tw - 1, ytop, 1, rh * len(rows), grid)
        if j < ncol:
            cx += colw[j]
    if footer:
        sc.text(pad, y + 6, footer, font=font, size=size * 0.92, color=(120, 126, 136), h=28, w=tw, align="right")
        sc.ocr(footer)
        y += fh
    if marker:
        _marker(sc, pad, H - pad - 18, (170, 175, 185), 10.5, w=tw)
        sc.ocr(TEST_MARKER)
    return _finish(sc, fmt, backend, path, quality, subsampling, text_hint, encoder, {"kind": "table", "style": "web"})


def _table_excel(rows, colw, rh, font, size, header, filename, sheet_name, min_width, fmt, backend, path, marker,
                 quality, subsampling, text_hint, encoder):
    rh = _lh(size, 1.75)
    ncol = len(colw)
    rn_w = 46
    tw = sum(colw)
    W = max(rn_w + tw + 60, min_width, 760)
    extra_cols = []
    while rn_w + tw + sum(extra_cols) < W - 18:
        extra_cols.append(72)
    nblank = 3
    title_h, ribbon_h, fbar_h, chead_h, tabs_h, status_h = 32, 30, 30, 22, 30, 24
    grid_top = title_h + ribbon_h + fbar_h
    H = grid_top + chead_h + rh * (len(rows) + nblank) + tabs_h + status_h
    green = (33, 115, 70)
    sc = Scene(W, H, (255, 255, 255))
    sc.rect(0, 0, W, title_h, green)
    t = "%s - Excel" % filename
    sc.text(0, 0, t, font=FONT_YAHEI, size=13, color=(255, 255, 255), h=title_h, w=W, align="center")
    sc.ocr(t)
    sc.rect(0, title_h, W, ribbon_h, (243, 243, 243))
    tabs = ["文件", "开始", "插入", "页面布局", "公式", "数据", "审阅", "视图"]
    rx = 14
    for k, tb in enumerate(tabs):
        w_ = sc.text(rx, title_h, tb, font=FONT_YAHEI, size=13, color=green if k == 1 else (68, 68, 68), h=ribbon_h)
        if k == 1:
            sc.rect(rx, title_h + ribbon_h - 3, w_, 3, green)
        rx += w_ + 22
    sc.ocr(" ".join(tabs))
    fy = title_h + ribbon_h
    sc.rect(0, fy, W, fbar_h, (255, 255, 255))
    sc.rect(0, fy + fbar_h - 1, W, 1, (210, 210, 210))
    sc.frame(6, fy + 4, 80, fbar_h - 8, (200, 200, 200))
    sc.text(12, fy + 4, "A1", font=FONT_YAHEI, size=12.5, color=(40, 40, 40), h=fbar_h - 8)
    sc.text(100, fy, "fx", font=FONT_CONSOLAS, size=14, color=(90, 90, 90), h=fbar_h)
    a1 = rows[0][0] if rows and rows[0] else ""
    sc.text(128, fy, a1, font=font, size=12.5, color=(40, 40, 40), h=fbar_h, w=W - 140)
    sc.ocr(("A1 fx " + a1).rstrip())
    hdr_bg, gridc, hdr_txt = (240, 240, 240), (218, 220, 224), (68, 68, 68)
    y = grid_top
    sc.rect(0, y, W, chead_h, hdr_bg)
    sc.rect(0, y + chead_h - 1, W, 1, (190, 190, 190))
    allw = colw + extra_cols
    cx = rn_w
    letters = []
    for j, w_ in enumerate(allw):
        L = _col_letter(j)
        sc.text(cx, y, L, font=FONT_YAHEI, size=12, color=hdr_txt, h=chead_h, w=w_, align="center")
        sc.rect(cx + w_ - 1, y, 1, chead_h, (200, 200, 200))
        letters.append(L)
        cx += w_
    sc.ocr(" ".join(letters))
    y += chead_h
    gy0 = y
    nr = len(rows) + nblank
    sc.rect(0, y, rn_w, rh * nr, hdr_bg)
    for i in range(nr):
        sc.text(0, y + i * rh, str(i + 1), font=FONT_YAHEI, size=12, color=hdr_txt, h=rh, w=rn_w - 4, align="center")
        sc.rect(rn_w, y + (i + 1) * rh - 1, W - rn_w, 1, gridc)
        sc.rect(0, y + (i + 1) * rh - 1, rn_w, 1, (200, 200, 200))
    sc.rect(rn_w - 1, gy0, 1, rh * nr, (190, 190, 190))
    cx = rn_w
    for w_ in allw:
        sc.rect(cx + w_ - 1, gy0, 1, rh * nr, gridc)
        cx += w_
    for i, r in enumerate(rows):
        cx = rn_w
        hd = header and i == 0
        for j, cell in enumerate(r):
            right = (not hd) and bool(_NUM_RE.match(cell.strip()))
            sc.text(cx + 5, y, cell, font=font, size=size, bold=hd, color=(0, 0, 0), h=rh, w=colw[j] - 10,
                    align="right" if right else "left")
            cx += colw[j]
        sc.ocr(" ".join([str(i + 1)] + [c for c in r if c.strip()]))
        y += rh
    for i in range(nblank):
        sc.ocr(str(len(rows) + i + 1))
    sc.frame(rn_w - 1, gy0 - 1, colw[0] + 1, rh + 1, green, 2)
    sc.rect(rn_w + colw[0] - 4, gy0 + rh - 4, 6, 6, green)
    ty = gy0 + rh * nr
    sc.rect(0, ty, W, tabs_h, (240, 240, 240))
    sc.rect(0, ty, W, 1, (200, 200, 200))
    sc.polyline([(16, ty + 10), (11, ty + 15), (16, ty + 20)], (150, 150, 150), 1.2)
    sc.polyline([(30, ty + 10), (35, ty + 15), (30, ty + 20)], (150, 150, 150), 1.2)
    stw = raster.text_width(sheet_name, FONT_YAHEI, 12.5) + 32
    sc.rect(50, ty, stw, tabs_h - 2, (255, 255, 255))
    sc.rect(50, ty + tabs_h - 4, stw, 3, green)
    sc.text(50, ty, sheet_name, font=FONT_YAHEI, size=12.5, bold=True, color=green, h=tabs_h - 3, w=stw,
            align="center")
    sc.ellipse(50 + stw + 14, ty + 7, 16, 16, outline=(120, 120, 120), width=1)
    sc.line(50 + stw + 22, ty + 11, 50 + stw + 22, ty + 19, (120, 120, 120), 1)
    sc.line(50 + stw + 18, ty + 15, 50 + stw + 26, ty + 15, (120, 120, 120), 1)
    sc.ocr(sheet_name)
    sy = ty + tabs_h
    sc.rect(0, sy, W, status_h, (243, 243, 243))
    sc.text(10, sy, "就绪", font=FONT_YAHEI, size=12, color=(80, 80, 80), h=status_h)
    sc.ocr("就绪")
    if marker:
        _marker(sc, 0, sy + 1, (150, 150, 150), 10, align="right", w=W - 12)
        sc.ocr(TEST_MARKER)
    return _finish(sc, fmt, backend, path, quality, subsampling, text_hint, encoder,
                   {"kind": "table", "style": "excel"})


# ---------------------------------------------------------------------------
# 5. 聊天窗口截图
# ---------------------------------------------------------------------------
_AVATAR_COLORS = [(87, 140, 230), (234, 128, 76), (76, 175, 125), (160, 110, 220), (220, 90, 120), (70, 170, 190),
                  (200, 160, 60)]


def _avatar(sc: Scene, x, y, s, nick):
    c = _AVATAR_COLORS[_stable_hash(nick) % len(_AVATAR_COLORS)]
    sc.rrect(x, y, s, s, 4, fill=c)
    light = _mix(c, (255, 255, 255), 0.75)
    sc.ellipse(x + s * 0.32, y + s * 0.16, s * 0.36, s * 0.36, fill=light)
    pts = []
    for k in range(13):
        a = math.pi * k / 12
        pts.append((x + s / 2.0 - math.cos(a) * s * 0.33, y + s * 0.95 - math.sin(a) * s * 0.36))
    sc.polygon(pts, light)


def chat_screenshot(messages, title: str = "项目群", fmt: str = "png", *, width: int = 760, size: float = 15,
                    font: str = FONT_YAHEI, show_self_nick: bool = False, backend: str = "auto", path=None,
                    marker: bool = True, quality: int = 90, subsampling: str = "420", text_hint: str = "antialias",
                    encoder: str = "native") -> Artifact:
    """聊天窗口截图（PC 即时通讯风格：标题栏、头像、昵称、白色/绿色气泡、居中时间、底部输入区与"发送(S)"按钮）。

    messages   [(nick, time, text, is_self), ...] 或 dict（键 nick/time/text/is_self）。
               time 与上一条不同时在消息上方居中显示；time 为 None/"" 不显示。
               text 可含换行，超宽自动折行（西文单词不拆）。
    title      窗口标题（群名或联系人名）
    show_self_nick  是否也显示自己的昵称（默认不显示，与常见客户端一致）
    ocr_lines：标题、[时间]、[昵称]、气泡文字各行……、"发送(S)"、TEST_MARKER。
    """
    norm = []
    for m in messages:
        if isinstance(m, dict):
            norm.append((str(m.get("nick", "")), m.get("time"), str(m.get("text", "")), bool(m.get("is_self"))))
        else:
            nick, tm, text, me = (list(m) + [False])[:4]
            norm.append((str(nick), tm, str(text), bool(me)))
    W = width
    bar_h, inp_h = 54, 150
    av = 38
    lh = _lh(size, 1.5)
    maxw = W * 0.56
    layout = []
    y = bar_h + 14
    prev_t = None
    for nick, tm, text, me in norm:
        item = {"nick": nick, "time": tm, "me": me}
        if tm and tm != prev_t:
            item["ty"] = y
            y += 30
        prev_t = tm or prev_t
        lines = []
        for para in text.split("\n"):
            lines.extend(wrap_text(para, font, size, maxw))
        item["lines"] = lines
        bw = max(raster.text_width(s, font, size) for s in lines) + 24
        item["bw"] = max(bw, 40)
        show_nick = (not me) or show_self_nick
        item["show_nick"] = show_nick
        item["y"] = y
        bh = len(lines) * lh + 18
        item["bh"] = bh
        y += (20 if show_nick else 0) + max(bh, av) + 18
        layout.append(item)
    H = int(max(y + 10, 360)) + inp_h
    sc = Scene(W, H, (245, 245, 245))
    sc.rect(0, 0, W, bar_h, (245, 245, 245))
    sc.text(24, 0, title, font=font, size=17, bold=False, color=(25, 25, 25), h=bar_h, w=W - 120)
    sc.ocr(title)
    for k in range(3):
        sc.ellipse(W - 44 + k * 8, bar_h / 2.0 - 2, 4, 4, fill=(100, 100, 100))
    sc.rect(0, bar_h - 1, W, 1, (222, 222, 222))
    for it in layout:
        if "ty" in it:
            sc.text(0, it["ty"], str(it["time"]), font=font, size=12, color=(165, 165, 165), h=24, w=W,
                    align="center")
            sc.ocr(str(it["time"]))
        y = it["y"]
        me = it["me"]
        ax = W - 24 - av if me else 24
        _avatar(sc, ax, y, av, it["nick"])
        by = y
        if it["show_nick"]:
            if me:
                sc.text(0, y - 2, it["nick"], font=font, size=12, color=(150, 150, 150), h=20, w=ax - 12, align="right")
            else:
                sc.text(ax + av + 12, y - 2, it["nick"], font=font, size=12, color=(150, 150, 150), h=20)
            sc.ocr(it["nick"])
            by = y + 20
        bw, bh = it["bw"], it["bh"]
        fill = (149, 236, 105) if me else (255, 255, 255)
        bx = ax - 12 - bw if me else ax + av + 12
        sc.rrect(bx, by, bw, bh, 5, fill=fill)
        if me:
            sc.polygon([(bx + bw - 0.5, by + 12), (bx + bw + 6, by + 18), (bx + bw - 0.5, by + 24)], fill)
        else:
            sc.polygon([(bx + 0.5, by + 12), (bx - 6, by + 18), (bx + 0.5, by + 24)], fill)
        ty = by + 9
        for s in it["lines"]:
            sc.text(bx + 12, ty, s, font=font, size=size, color=(25, 25, 25), h=lh, w=bw - 24)
            sc.ocr(s)
            ty += lh
    iy = H - inp_h
    sc.rect(0, iy, W, inp_h, (245, 245, 245))
    sc.rect(0, iy, W, 1, (222, 222, 222))
    ic = (110, 110, 110)
    sc.ellipse(22, iy + 12, 20, 20, outline=ic, width=1.4)
    sc.ellipse(28, iy + 18, 2.5, 2.5, fill=ic)
    sc.ellipse(34, iy + 18, 2.5, 2.5, fill=ic)
    sc.polyline([(27, iy + 25), (32, iy + 28), (37, iy + 25)], ic, 1.3)
    sc.rrect(58, iy + 14, 20, 16, 2, outline=ic, width=1.4)
    sc.line(58, iy + 19, 78, iy + 19, ic, 1.2)
    sc.ellipse(96, iy + 12, 9, 9, outline=ic, width=1.3)
    sc.ellipse(96, iy + 22, 9, 9, outline=ic, width=1.3)
    sc.line(104, iy + 19, 116, iy + 13, ic, 1.3)
    sc.line(104, iy + 24, 116, iy + 30, ic, 1.3)
    sc.rrect(W - 122, H - 46, 100, 32, 4, fill=(233, 233, 233))
    sc.text(W - 122, H - 46, "发送(S)", font=font, size=14, color=(7, 193, 96), h=32, w=100, align="center")
    sc.ocr("发送(S)")
    if marker:
        _marker(sc, 22, H - 40, (185, 185, 185), 10.5)
        sc.ocr(TEST_MARKER)
    return _finish(sc, fmt, backend, path, quality, subsampling, text_hint, encoder, {"kind": "chat"})


# ---------------------------------------------------------------------------
# 6. 监控大屏
# ---------------------------------------------------------------------------
_STATUS_COLORS = {"ok": (46, 204, 113), "warn": (241, 196, 15), "crit": (231, 76, 60), None: (0, 214, 255)}


def dashboard_screenshot(title: str, panels: Sequence[dict], fmt: str = "png", *, width: int = 1280,
                         height: Optional[int] = None, cols: Optional[int] = None, dt=None,
                         subtitle: Optional[str] = None, panel_height: int = 230, backend: str = "auto", path=None,
                         marker: bool = True, quality: int = 90, subsampling: str = "420",
                         text_hint: str = "antialias", encoder: str = "native") -> Artifact:
    """监控大屏截图（深色背景、标题栏、多块面板：指标名、大号数值+单位、说明行、简易折线/柱状图）。

    title     大屏标题（居中）
    panels    [{"title": 指标名, "value": 数值(str/int/float), "unit": 单位, "series": [数...],
               "kind": "line"|"bar", "status": None|"ok"|"warn"|"crit", "note": str 或 [str...],
               "labels": [柱状图横轴标签...]}]，除 title/value 外均可省略
    cols      每行面板数（默认按数量自动：≤4 一行，否则 3 或 4 列）
    dt        右上角时间（默认 DEFAULT_DT），格式 YYYY-MM-DD HH:MM:SS
    subtitle  左上角副标题（如 "数据中心运维监控"）
    ocr_lines：副标题、标题、时间、各面板（指标名、"数值 单位"、说明行、横轴标签）、TEST_MARKER。
    """
    dt = dt or DEFAULT_DT
    n = max(1, len(panels))
    if cols is None:
        cols = n if n <= 4 else (3 if n in (5, 6, 9) else 4)
    nrows = (n + cols - 1) // cols
    W = width
    head_h = 76
    mg = 18
    if height is not None:
        panel_height = max(150, int((height - head_h - mg * (nrows + 1) - 22) / nrows))
    H = height or (head_h + mg + nrows * (panel_height + mg) + 22)
    bg = (6, 16, 36)
    sc = Scene(W, H, bg)
    for i in range(12):
        sc.rect(0, i * head_h / 12.0, W, head_h / 12.0 + 1, _mix((14, 34, 74), bg, i / 11.0))
    cyan = (0, 200, 255)
    tw = raster.text_width(title, FONT_YAHEI, 27) + 120
    sc.polyline([(0, 56), (W / 2.0 - tw / 2 - 40, 56), (W / 2.0 - tw / 2, 70), (W / 2.0 + tw / 2, 70),
                 (W / 2.0 + tw / 2 + 40, 56), (W, 56)], cyan, 1.5)
    sc.polygon([(W / 2.0 - tw / 2, 70), (W / 2.0 + tw / 2, 70), (W / 2.0 + tw / 2 - 14, 74),
                (W / 2.0 - tw / 2 + 14, 74)], (0, 200, 255, 160))
    if subtitle:
        sc.text(24, 10, subtitle, font=FONT_YAHEI, size=15, color=(120, 175, 230), h=36, w=W / 3.0)
        sc.ocr(subtitle)
    sc.text(0, 6, title, font=FONT_YAHEI, size=27, bold=True, color=(224, 240, 255), h=46, w=W, align="center")
    sc.ocr(title)
    ts = dt.strftime("%Y-%m-%d %H:%M:%S")
    sc.text(W - 24 - 260, 10, ts, font=FONT_CONSOLAS, size=16, color=(120, 175, 230), h=36, w=260, align="right")
    sc.ocr(ts)
    pw = (W - mg * (cols + 1)) / float(cols)
    ph = panel_height
    for k, p in enumerate(panels):
        r, c = divmod(k, cols)
        x = mg + c * (pw + mg)
        y = head_h + mg + r * (ph + mg)
        sc.rrect(x, y, pw, ph, 4, fill=(11, 29, 58), outline=(28, 72, 128), width=1)
        L = 12
        for (px, py, dx, dy) in ((x, y, 1, 1), (x + pw, y, -1, 1), (x, y + ph, 1, -1), (x + pw, y + ph, -1, -1)):
            sc.polyline([(px + dx * L, py + dy * 1), (px + dx * 1, py + dy * 1), (px + dx * 1, py + dy * L)], cyan, 2)
        sc.rect(x + 14, y + 16, 4, 16, cyan)
        ptitle = str(p.get("title", ""))
        sc.text(x + 26, y + 12, ptitle, font=FONT_YAHEI, size=15, color=(165, 205, 245), h=24, w=pw - 40)
        sc.ocr(ptitle)
        col = _STATUS_COLORS.get(p.get("status"), _STATUS_COLORS[None])
        val = "" if p.get("value") is None else str(p.get("value"))
        unit = str(p.get("unit", "") or "")
        vy = y + 44
        vw = sc.text(x + 18, vy, val, font=FONT_CONSOLAS, size=34, bold=True, color=col, h=46)
        if unit:
            sc.text(x + 18 + vw + 6, vy + 8, unit, font=FONT_YAHEI, size=15, color=(130, 170, 215), h=38)
        if p.get("status") in ("warn", "crit"):
            sc.ellipse(x + pw - 30, y + 18, 10, 10, fill=col)
        sc.ocr((val + " " + unit).strip())
        ny = vy + 50
        notes = _as_lines(p.get("note"))
        for nt in notes:
            sc.text(x + 18, ny, nt, font=FONT_YAHEI, size=13, color=(135, 160, 195), h=20, w=pw - 36)
            sc.ocr(nt)
            ny += 21
        series = p.get("series")
        labels = [str(v) for v in (p.get("labels") or [])]
        if series:
            cx0, cx1 = x + 18, x + pw - 18
            cy0, cy1 = ny + 8, y + ph - (32 if labels else 16)
            if cy1 - cy0 >= 30:
                for gi in range(4):
                    gy = cy0 + (cy1 - cy0) * gi / 3.0
                    sc.rect(cx0, gy, cx1 - cx0, 1, (24, 52, 92))
                vals = [float(v) for v in series]
                lo, hi = min(vals + [0.0]), max(vals)
                if hi <= lo:
                    hi = lo + 1
                hi = hi + (hi - lo) * 0.1
                kind = p.get("kind", "line")
                if kind == "bar":
                    m = len(vals)
                    slot = (cx1 - cx0) / m
                    for i, v in enumerate(vals):
                        bh_ = (v - lo) / (hi - lo) * (cy1 - cy0)
                        bx = cx0 + i * slot + slot * 0.2
                        sc.rect(bx, cy1 - bh_, slot * 0.6, bh_, _mix(col, (0, 90, 200), 0.35))
                        sc.rect(bx, cy1 - bh_, slot * 0.6, 2, col)
                    for i, lb in enumerate(labels[:m]):
                        sc.text(cx0 + i * slot, cy1 + 2, lb, font=FONT_YAHEI, size=11.5, color=(120, 150, 190),
                                h=18, w=slot, align="center")
                else:
                    m = len(vals)
                    step = (cx1 - cx0) / max(1, m - 1)
                    pts = [(cx0 + i * step, cy1 - (v - lo) / (hi - lo) * (cy1 - cy0)) for i, v in enumerate(vals)]
                    if m == 1:
                        pts.append((cx1, pts[0][1]))
                    sc.polygon(pts + [(pts[-1][0], cy1), (pts[0][0], cy1)], col[:3] + (45,))
                    sc.polyline(pts, col, 2)
                    lx, ly = pts[-1]
                    sc.ellipse(lx - 3.5, ly - 3.5, 7, 7, fill=col)
                    for i, lb in enumerate(labels[:m]):
                        sc.text(cx0 + i * step - 30, cy1 + 2, lb, font=FONT_YAHEI, size=11.5, color=(120, 150, 190),
                                h=18, w=60, align="center")
                if labels:
                    sc.ocr(" ".join(labels[:len(vals)]))
    if marker:
        _marker(sc, 0, H - 21, (60, 90, 130), 10.5, align="right", w=W - 20)
        sc.ocr(TEST_MARKER)
    return _finish(sc, fmt, backend, path, quality, subsampling, text_hint, encoder,
                   {"kind": "dashboard", "panels": len(panels)})


# ---------------------------------------------------------------------------
# 7. 模拟扫描件
# ---------------------------------------------------------------------------

def scanned_document(lines, rng, fmt: str = "jpeg", rotate_deg: Optional[float] = None, noise: float = 0.012, *,
                     width: int = 1000, height: Optional[int] = None, title: Optional[str] = None,
                     font: str = FONT_SIMSUN, size: float = 20, seal: Optional[str] = None,
                     footer: Optional[str] = None, quality: int = 80, backend: str = "auto", path=None,
                     marker: bool = True, subsampling: str = "420", text_hint: str = "antialias",
                     encoder: str = "native") -> Artifact:
    """模拟扫描件：浅灰纸面、正文（宋体）、可选红色印章，整体略微旋转并叠加种子化噪点。

    lines       正文行（str 或列表；超宽自动折行；"" 为段间空行）
    rng         random.Random：决定噪点种子与默认旋转角（同种子输出字节一致）
    fmt         默认 jpeg（扫描件常见）
    rotate_deg  旋转角度（正值顺时针）；None 时取 rng.uniform(-1.2, 1.2)；0 不旋转
    noise       噪点密度（占像素比例，0 关闭），噪点由 rng 生成的种子确定（两个后端算法逐位一致）
    width/height  页面像素尺寸（height 默认按 A4 比例 1.414，内容更长时自动加高）
    title       标题（黑体加粗居中）
    seal        印章文字（红色圆章 + 五角星 + 横排文字）
    footer      页脚（如 "第 1 页 共 1 页"）
    quality     JPEG 质量
    meta 额外包含 rotate_deg、noise_seed、noise。
    """
    margin = int(width * 0.1)
    maxw = width - 2 * margin
    lh = _lh(size, 1.75)
    body = []
    for s in _as_lines(lines):
        body.extend(wrap_text(s, font, size, maxw) if s.strip() else [""])
    tsize = size * 1.5
    content_h = margin + (_lh(tsize, 2.0) if title else 0) + lh * len(body) + (180 if seal else 0) + 80 + margin
    H = max(int(height or round(width * 1.414)), int(content_h))
    ink = (30, 30, 34)
    sc = Scene(width, H, (238, 238, 234))
    y = margin
    if title:
        sc.text(margin, y, title, font=FONT_SIMHEI, size=tsize, bold=True, color=ink, h=_lh(tsize, 1.6), w=maxw,
                align="center")
        sc.ocr(title)
        y += _lh(tsize, 2.0)
    for s in body:
        if s:
            sc.text(margin, y, s, font=font, size=size, color=ink, h=lh, w=maxw)
            sc.ocr(s)
        y += lh
    if seal:
        d = 156
        sx, sy = width - margin - d - 10, min(y + 10, H - margin - d - 40)
        red = (210, 36, 36, 215)
        sc.ellipse(sx, sy, d, d, outline=red, width=4.5)
        cxs, cys = sx + d / 2.0, sy + d / 2.0 - 12
        pts = []
        for k in range(10):
            rad = 24 if k % 2 == 0 else 9.5
            a = -math.pi / 2 + k * math.pi / 5
            pts.append((cxs + rad * math.cos(a), cys + rad * math.sin(a)))
        sc.polygon(pts, red)
        ssz = min(16.0, (d - 36) / max(1.0, raster.text_width(seal, FONT_SIMHEI, 1.0)))
        sc.text(sx, sy + d / 2.0 + 18, seal, font=FONT_SIMHEI, size=ssz, bold=True, color=red, h=ssz * 1.6, w=d,
                align="center")
        sc.ocr(seal)
    if footer:
        sc.text(margin, H - margin * 0.6 - 24, footer, font=font, size=size * 0.8, color=(70, 70, 74), h=24, w=maxw,
                align="center")
        sc.ocr(footer)
    if marker:
        _marker(sc, margin, H - margin * 0.6, (120, 120, 124), max(10, size * 0.55), w=maxw, align="right")
        sc.ocr(TEST_MARKER)
    if rotate_deg is None:
        rotate_deg = round(rng.uniform(-1.2, 1.2), 2)
    seed = rng.randrange(1, 2147483646)
    if rotate_deg:
        sc.rotate(rotate_deg, (206, 206, 201))
    if noise and noise > 0:
        total = int(width * H * float(noise))
        s2 = seed * 7 % 2147483647 or 1
        s3 = seed * 13 % 2147483647 or 1
        sc.noise(seed, int(total * 0.3), 70, 165)
        sc.noise(s2, int(total * 0.5), 175, 222)
        sc.noise(s3, int(total * 0.2), 244, 255)
    return _finish(sc, fmt, backend, path, quality, subsampling, text_hint, encoder,
                   {"kind": "scan", "rotate_deg": rotate_deg, "noise_seed": seed, "noise": noise})


# ---------------------------------------------------------------------------
# 8. 供其他模块内嵌用的小图
# ---------------------------------------------------------------------------

def small_image(text, fmt: str = "png", *, size: float = 14, fg=(0, 0, 0), bg=(255, 255, 255),
                font: str = FONT_YAHEI, padding: int = 6, marker: bool = False, quality: int = 85,
                backend: str = "auto") -> bytes:
    """渲染一张紧凑的小文字图片并直接返回字节（供 pdf 扫描件、docx 内嵌图、邮件 cid 图片使用）。

    text  str 或多行列表；其余参数同 render_text（marker 默认 False）。
    需要 ocr 文字时请用 render_text 取 Artifact。
    """
    return render_text(text, fmt=fmt, font=font, size=size, fg=fg, bg=bg, backend=backend, padding=padding,
                       line_spacing=1.4, marker=marker, quality=quality).data


def small_png(text, **kw) -> bytes:
    """小 PNG 字节（参数见 small_image）。"""
    return small_image(text, "png", **kw)


def small_jpeg(text, **kw) -> bytes:
    """小 JPEG 字节（参数见 small_image；quality 默认 85）。"""
    return small_image(text, "jpeg", **kw)
