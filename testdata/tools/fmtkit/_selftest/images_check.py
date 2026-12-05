"""images 模块的独立校验（python3 -m fmtkit._selftest.images_check）。

内容：
1. 独立解码器（与编码器分开实现）：PNG（zlib inflate + 5 种过滤器反过滤 + CRC 校验）、BMP（头字段 + 像素）、
   GIF（LZW 解码，变长码/清除码）、TIFF（IFD 解析、标签升序、条带读取）、JPEG（baseline 哈夫曼解码 + IDCT，
   与原图算 PSNR）、WebP（VP8L 前缀码与 LZ77 解码）。
2. 外部交叉验证（仅在本容器可用时运行，不是 fmtkit 运行依赖）：ImageMagick convert 解码后逐像素比对
   （无损格式要求完全一致，JPEG 要求 PSNR>30dB）；file 命令识别；LibreOffice 把图片转 PDF 后用 pdfimages
   核对像素尺寸。
3. 确定性：同参数/同种子两次输出字节一致；不同 PYTHONHASHSEED 的新进程输出一致。
4. PowerShell 脚本静态检查：括号配对（识别字符串/注释）、PS7 专有语法、switch 分支与 OP_SCHEMA 一致、
   读取的每个 JSON 字段都由 Python 端生成、变量先赋值后使用、.NET 类型与成员白名单、BOM/CRLF/ASCII。
"""
from __future__ import annotations

import hashlib
import json
import math
import os
import random
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib

from fmtkit import images, raster
from fmtkit.common import TEST_MARKER

OUT = os.environ.get("FMTKIT_CHECK_OUT") or os.path.join(tempfile.gettempdir(), "fmtkit_images_check")
FAILS: list = []


def ok(cond, msg):
    print(("  OK   " if cond else "  FAIL ") + msg)
    if not cond:
        FAILS.append(msg)


# ===========================================================================
# 独立解码器
# ===========================================================================

def decode_png(data: bytes):
    """返回 (W, H, rgb bytes)。校验签名、各块 CRC、IHDR，支持 8 位灰度/RGB/调色板/灰度α/RGBA 与全部 5 种过滤器。"""
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "PNG 签名"
    pos = 8
    idat = b""
    plte = None
    ihdr = None
    seen_end = False
    while pos < len(data):
        ln = struct.unpack(">I", data[pos:pos + 4])[0]
        tag = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + ln]
        crc = struct.unpack(">I", data[pos + 8 + ln:pos + 12 + ln])[0]
        assert zlib.crc32(tag + body) & 0xFFFFFFFF == crc, "CRC %r" % tag
        if tag == b"IHDR":
            ihdr = struct.unpack(">IIBBBBB", body)
        elif tag == b"PLTE":
            plte = body
        elif tag == b"IDAT":
            idat += body
        elif tag == b"IEND":
            seen_end = True
            break
        pos += 12 + ln
    assert ihdr and seen_end
    W, H, depth, ctype, comp, filt, inter = ihdr
    assert depth == 8 and comp == 0 and filt == 0 and inter == 0
    ch = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ctype]
    bpp = ch
    raw = zlib.decompress(idat)
    stride = W * ch
    assert len(raw) == H * (stride + 1), "IDAT 长度"
    prev = bytearray(stride)
    out = bytearray()
    for y in range(H):
        ft = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride):
            a = line[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if ft == 1:
                line[i] = (line[i] + a) & 0xFF
            elif ft == 2:
                line[i] = (line[i] + b) & 0xFF
            elif ft == 3:
                line[i] = (line[i] + ((a + b) >> 1)) & 0xFF
            elif ft == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[i] = (line[i] + pr) & 0xFF
            else:
                assert ft == 0, "未知过滤器 %d" % ft
        prev = line
        if ctype == 2:
            out += line
        elif ctype == 6:
            out += bytes(v for i, v in enumerate(line) if i % 4 != 3)
        elif ctype == 0:
            out += bytes(v for v in line for _ in range(3))
        elif ctype == 4:
            out += bytes(line[i] for i in range(0, len(line), 2) for _ in range(3))
        else:
            out += b"".join(plte[v * 3:v * 3 + 3] for v in line)
    return W, H, bytes(out)


def decode_bmp_independent(data: bytes):
    assert data[:2] == b"BM"
    size, r1, r2, off = struct.unpack("<IHHI", data[2:14])
    assert size == len(data), "BMP 文件长度字段"
    hs, W, H, planes, bpp, comp, isz, xr, yr, cu, ci = struct.unpack("<IiiHHIIiiII", data[14:54])
    assert hs == 40 and planes == 1 and bpp == 24 and comp == 0 and off == 54
    row = (W * 3 + 3) // 4 * 4
    assert isz == row * abs(H)
    out = bytearray()
    for y in range(abs(H)):
        sy = abs(H) - 1 - y if H > 0 else y
        r = data[off + sy * row:off + sy * row + W * 3]
        for x in range(W):
            out += bytes((r[3 * x + 2], r[3 * x + 1], r[3 * x]))
    return W, abs(H), bytes(out)


def decode_gif(data: bytes):
    assert data[:6] in (b"GIF87a", b"GIF89a")
    W, H, packed, bgi, asp = struct.unpack("<HHBBB", data[6:13])
    pos = 13
    gct = None
    if packed & 0x80:
        n = 2 << (packed & 7)
        gct = data[pos:pos + 3 * n]
        pos += 3 * n
    while data[pos] == 0x21:  # 扩展块
        pos += 2
        while data[pos]:
            pos += data[pos] + 1
        pos += 1
    assert data[pos] == 0x2C, "图像描述符"
    ix, iy, iw, ih, ip = struct.unpack("<HHHHB", data[pos + 1:pos + 10])
    assert (ix, iy, iw, ih) == (0, 0, W, H) and ip & 0x80 == 0 and ip & 0x40 == 0
    pos += 10
    mcs = data[pos]
    pos += 1
    lz = bytearray()
    while data[pos]:
        lz += data[pos + 1:pos + 1 + data[pos]]
        pos += data[pos] + 1
    pos += 1
    assert data[pos] == 0x3B, "trailer"
    # LZW 解码（标准解码器逻辑）
    clear, eoi = 1 << mcs, (1 << mcs) + 1
    bitpos = 0
    total = len(lz) * 8
    big = int.from_bytes(lz, "little")
    out = bytearray()
    cs = mcs + 1
    dic = [bytes([i]) for i in range(clear)] + [b"", b""]
    prev = None
    while True:
        assert bitpos + cs <= total, "LZW 数据提前结束"
        code = (big >> bitpos) & ((1 << cs) - 1)
        bitpos += cs
        if code == clear:
            cs = mcs + 1
            dic = dic[:clear + 2]
            prev = None
            continue
        if code == eoi:
            break
        if prev is None:
            entry = dic[code]
            out += entry
            prev = entry
            continue
        if code < len(dic):
            entry = dic[code]
            new = prev + entry[:1]
        else:
            assert code == len(dic), "非法 LZW 码 %d (dict %d)" % (code, len(dic))
            new = prev + prev[:1]
            entry = new
        if len(dic) < 4096:
            dic.append(new)
            if len(dic) == (1 << cs) and cs < 12:
                cs += 1
        out += entry
        prev = entry
    assert len(out) == W * H, "像素数 %d != %d" % (len(out), W * H)
    rgb = b"".join(gct[i * 3:i * 3 + 3] for i in out)
    return W, H, rgb


def decode_tiff(data: bytes):
    assert data[:4] == b"II*\x00"
    ifd = struct.unpack("<I", data[4:8])[0]
    assert ifd % 2 == 0, "IFD 必须字对齐"
    n = struct.unpack("<H", data[ifd:ifd + 2])[0]
    tags = {}
    last = -1
    TS = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8}
    for i in range(n):
        tag, typ, cnt, val = struct.unpack("<HHII", data[ifd + 2 + 12 * i:ifd + 14 + 12 * i])
        assert tag > last, "IFD 标签必须升序"
        last = tag
        sz = TS[typ] * cnt
        raw = data[ifd + 2 + 12 * i + 8:ifd + 14 + 12 * i] if sz <= 4 else data[val:val + sz]
        if typ == 3:
            v = list(struct.unpack("<%dH" % cnt, raw[:2 * cnt]))
        elif typ == 4:
            v = list(struct.unpack("<%dI" % cnt, raw[:4 * cnt]))
        elif typ == 5:
            v = [struct.unpack("<II", raw[8 * k:8 * k + 8]) for k in range(cnt)]
        else:
            v = raw
        tags[tag] = v
    nxt = struct.unpack("<I", data[ifd + 2 + 12 * n:ifd + 6 + 12 * n])[0]
    assert nxt == 0
    for req in (256, 257, 258, 259, 262, 273, 277, 278, 279, 282, 283, 296):
        assert req in tags, "缺少基线标签 %d" % req
    W, H = tags[256][0], tags[257][0]
    assert tags[258] == [8, 8, 8] and tags[259] in ([1], [5], [32773]) and tags[262] == [2] and tags[277] == [3]
    assert tags[284] == [1]
    rps = tags[278][0]
    assert len(tags[273]) == len(tags[279]) == (H + rps - 1) // rps
    pix = b"".join(data[o:o + c] for o, c in zip(tags[273], tags[279]))
    if tags[259] == [32773]:   # PackBits 解码
        src, out, i = pix, bytearray(), 0
        while i < len(src):
            n = src[i]
            i += 1
            if n < 128:
                out += src[i:i + n + 1]
                i += n + 1
            elif n > 128:
                out += bytes([src[i]]) * (257 - n)
                i += 1
        pix = bytes(out)
    elif tags[259] == [5]:     # TIFF LZW 解码（每条带独立；MSB 优先；提前一码加宽）
        outs = bytearray()
        for o, cnt in zip(tags[273], tags[279]):
            strip = data[o:o + cnt]
            big = int.from_bytes(strip, "big")
            total = len(strip) * 8
            bp = 0
            nb = 9
            dic = [bytes([i]) for i in range(256)] + [b"", b""]
            prev = None
            while True:
                assert bp + nb <= total, "TIFF LZW 数据提前结束"
                code = (big >> (total - bp - nb)) & ((1 << nb) - 1)
                bp += nb
                if code == 257:
                    break
                if code == 256:
                    dic = dic[:258]
                    nb = 9
                    prev = None
                    continue
                if prev is None:
                    entry = dic[code]
                else:
                    if code < len(dic):
                        entry = dic[code]
                    else:
                        assert code == len(dic)
                        entry = prev + prev[:1]
                    dic.append(prev + entry[:1])
                outs += entry
                prev = entry
                if len(dic) + 1 >= (1 << nb) and nb < 12:
                    nb += 1
        pix = bytes(outs)
    assert len(pix) == W * H * 3
    return W, H, pix, tags


class _JBits:
    def __init__(self, data, pos):
        self.d = data
        self.p = pos
        self.acc = 0
        self.n = 0

    def bit(self):
        if self.n == 0:
            b = self.d[self.p]
            self.p += 1
            if b == 0xFF:
                nb = self.d[self.p]
                assert nb == 0x00, "熵编码数据中出现标记 FF%02X" % nb
                self.p += 1
            self.acc = b
            self.n = 8
        self.n -= 1
        return (self.acc >> self.n) & 1

    def bits(self, k):
        v = 0
        for _ in range(k):
            v = (v << 1) | self.bit()
        return v


def decode_jpeg(data: bytes):
    """baseline 顺序 JPEG 解码（任意采样因子，最近邻上采样）。返回 (W, H, rgb)。"""
    assert data[:2] == b"\xff\xd8"
    pos = 2
    qt, ht = {}, {}
    comps = []
    W = H = 0
    rgb = None
    zz = raster._zigzag()
    while pos < len(data):
        assert data[pos] == 0xFF
        m = data[pos + 1]
        pos += 2
        if m == 0xD9:
            break
        L = struct.unpack(">H", data[pos:pos + 2])[0]
        seg = data[pos + 2:pos + L]
        if m == 0xDB:
            i = 0
            while i < len(seg):
                pq, tq = seg[i] >> 4, seg[i] & 15
                assert pq == 0
                tab = [0] * 64
                for k in range(64):
                    tab[zz[k]] = seg[i + 1 + k]
                qt[tq] = tab
                i += 65
        elif m == 0xC4:
            i = 0
            while i < len(seg):
                tc, th = seg[i] >> 4, seg[i] & 15
                counts = seg[i + 1:i + 17]
                syms = seg[i + 17:i + 17 + sum(counts)]
                d = {}
                code = 0
                k = 0
                for ln in range(1, 17):
                    for _ in range(counts[ln - 1]):
                        d[(ln, code)] = syms[k]
                        code += 1
                        k += 1
                    code <<= 1
                ht[(tc, th)] = d
                i += 17 + sum(counts)
        elif m == 0xC0:
            P, H, W, nf = struct.unpack(">BHHB", seg[:6])
            assert P == 8
            for k in range(nf):
                cid, hv, tq = seg[6 + 3 * k:9 + 3 * k]
                comps.append({"id": cid, "h": hv >> 4, "v": hv & 15, "tq": tq})
        elif m in (0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
            raise AssertionError("不是 baseline JPEG（SOF%X）" % (m - 0xC0))
        elif m == 0xDA:
            ns = seg[0]
            sel = {}
            for k in range(ns):
                cid, t = seg[1 + 2 * k], seg[2 + 2 * k]
                sel[cid] = (t >> 4, t & 15)
            assert seg[1 + 2 * ns:4 + 2 * ns] == bytes([0, 63, 0])
            hmax = max(c["h"] for c in comps)
            vmax = max(c["v"] for c in comps)
            mw, mh = 8 * hmax, 8 * vmax
            mx_n, my_n = (W + mw - 1) // mw, (H + mh - 1) // mh
            planes = {}
            for c in comps:
                planes[c["id"]] = (mx_n * c["h"] * 8, [0.0] * (mx_n * c["h"] * 8 * my_n * c["v"] * 8))
            br = _JBits(data, pos + L)
            pred = {c["id"]: 0 for c in comps}
            A = raster._DCT_A

            def dec(table):
                ln = code = 0
                while True:
                    code = (code << 1) | br.bit()
                    ln += 1
                    s = table.get((ln, code))
                    if s is not None:
                        return s
                    assert ln < 16, "哈夫曼码无效"

            def ext(v, s):
                return v if v >= (1 << (s - 1)) else v - (1 << s) + 1

            for my in range(my_n):
                for mx in range(mx_n):
                    for c in comps:
                        dct_t = ht[(0, sel[c["id"]][0])]
                        act = ht[(1, sel[c["id"]][1])]
                        q = qt[c["tq"]]
                        pw, plane = planes[c["id"]]
                        for by in range(c["v"]):
                            for bx in range(c["h"]):
                                coef = [0] * 64
                                s = dec(dct_t)
                                diff = ext(br.bits(s), s) if s else 0
                                pred[c["id"]] += diff
                                coef[0] = pred[c["id"]] * q[0]
                                k = 1
                                while k < 64:
                                    rs = dec(act)
                                    r, s = rs >> 4, rs & 15
                                    if s == 0:
                                        if r == 15:
                                            k += 16
                                            continue
                                        break
                                    k += r
                                    nat = zz[k]
                                    coef[nat] = ext(br.bits(s), s) * q[nat]
                                    k += 1
                                # IDCT: f = A^T F A
                                t = [[sum(A[u][x] * coef[v * 8 + u] for u in range(8)) for x in range(8)]
                                     for v in range(8)]
                                ox = (mx * c["h"] + bx) * 8
                                oy = (my * c["v"] + by) * 8
                                for y in range(8):
                                    row = [sum(A[v][y] * t[v][x] for v in range(8)) for x in range(8)]
                                    o = (oy + y) * pw + ox
                                    plane[o:o + 8] = row
            pos = br.p
            # 跳到下一个标记
            while not (data[pos] == 0xFF and data[pos + 1] not in (0x00,)):
                pos += 1
            out = bytearray()
            Yc = comps[0]
            for y in range(H):
                for x in range(W):
                    vals = []
                    for c in comps:
                        pw, plane = planes[c["id"]]
                        sx = x * c["h"] // hmax
                        sy = y * c["v"] // vmax
                        vals.append(plane[sy * pw + sx])
                    Y_, Cb, Cr = vals[0] + 128, vals[1], vals[2]
                    r = Y_ + 1.402 * Cr
                    g = Y_ - 0.344136 * Cb - 0.714136 * Cr
                    b = Y_ + 1.772 * Cb
                    out += bytes(max(0, min(255, int(round(v)))) for v in (r, g, b))
            rgb = bytes(out)
            continue
        pos += L
    assert rgb is not None
    return W, H, rgb


class _LSBR:
    def __init__(self, data):
        self.v = int.from_bytes(data, "little")
        self.p = 0
        self.n = len(data) * 8

    def read(self, k):
        assert self.p + k <= self.n, "VP8L 数据提前结束"
        r = (self.v >> self.p) & ((1 << k) - 1)
        self.p += k
        return r


def _vp8l_table(lens):
    nz = [i for i, l in enumerate(lens) if l]
    if len(nz) == 1:
        return {"single": nz[0]}
    kraft = sum(1 << (15 - l) for l in lens if l)
    assert kraft == 1 << 15, "前缀码不完备"
    codes = raster.canonical_codes(lens)
    return {(l, codes[s]): s for s, l in enumerate(lens) if l}


def _vp8l_sym(rd, tab):
    if "single" in tab:
        return tab["single"]
    ln = code = 0
    while True:
        code = (code << 1) | rd.read(1)
        ln += 1
        s = tab.get((ln, code))
        if s is not None:
            return s
        assert ln <= 15


def _vp8l_code(rd, size):
    lens = [0] * size
    if rd.read(1):
        ns = rd.read(1) + 1
        s0 = rd.read(8 if rd.read(1) else 1)
        lens[s0] = 1
        if ns == 2:
            lens[rd.read(8)] = 1
        return _vp8l_table(lens)
    order = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]
    ncl = rd.read(4) + 4
    cll = [0] * 19
    for i in range(ncl):
        cll[order[i]] = rd.read(3)
    clt = _vp8l_table(cll)
    if rd.read(1):
        nb = 2 + 2 * rd.read(3)
        maxs = 2 + rd.read(nb)
    else:
        maxs = size
    sym = 0
    prev = 8
    while sym < size and maxs > 0:
        maxs -= 1
        c = _vp8l_sym(rd, clt)
        if c < 16:
            lens[sym] = c
            sym += 1
            if c:
                prev = c
        else:
            eb, off = {16: (2, 3), 17: (3, 3), 18: (7, 11)}[c]
            rep = rd.read(eb) + off
            assert sym + rep <= size
            val = prev if c == 16 else 0
            for _ in range(rep):
                lens[sym] = val
                sym += 1
    return _vp8l_table(lens)


def decode_webp(data: bytes):
    assert data[:4] == b"RIFF" and data[8:12] == b"WEBP" and data[12:16] == b"VP8L"
    assert struct.unpack("<I", data[4:8])[0] == len(data) - 8, "RIFF 长度"
    ln = struct.unpack("<I", data[16:20])[0]
    body = data[20:20 + ln]
    assert body[0] == 0x2F
    rd = _LSBR(body[1:])
    W = rd.read(14) + 1
    H = rd.read(14) + 1
    rd.read(1)
    assert rd.read(3) == 0
    assert rd.read(1) == 0, "本解码器只支持无变换"
    assert rd.read(1) == 0, "本解码器只支持无颜色缓存"
    assert rd.read(1) == 0, "本解码器只支持单组前缀码"
    tg = _vp8l_code(rd, 280)
    tr, tb, ta = _vp8l_code(rd, 256), _vp8l_code(rd, 256), _vp8l_code(rd, 256)
    td = _vp8l_code(rd, 40)

    def pref(sym):
        if sym < 4:
            return sym + 1
        eb = (sym - 2) >> 1
        off = (2 + (sym & 1)) << eb
        return off + rd.read(eb) + 1

    plane = {1: (0, 1), 2: (1, 0)}  # kCodeToPlane 的前两项：(xoffset, yoffset)
    N = W * H
    pix = []
    while len(pix) < N:
        s = _vp8l_sym(rd, tg)
        if s < 256:
            r = _vp8l_sym(rd, tr)
            b = _vp8l_sym(rd, tb)
            _vp8l_sym(rd, ta)
            pix.append((r, s, b))
        else:
            length = pref(s - 256)
            dcode = pref(_vp8l_sym(rd, td))
            if dcode > 120:
                dist = dcode - 120
            else:
                assert dcode in plane, "本解码器只实现了距离码 1、2"
                xo, yo = plane[dcode]
                dist = max(1, xo + yo * W)
            for _ in range(length):
                pix.append(pix[-dist])
    assert len(pix) == N
    return W, H, b"".join(bytes(p) for p in pix)


def psnr(a: bytes, b: bytes) -> float:
    assert len(a) == len(b)
    mse = sum((x - y) * (x - y) for x, y in zip(a, b)) / len(a)
    return 99.0 if mse == 0 else 10 * math.log10(255 * 255 / mse)


# ===========================================================================
# PowerShell 脚本静态检查
# ===========================================================================
KNOWN_TYPES = {
    "System.Drawing.Color": {"FromArgb"},
    "System.Drawing.PointF": {"new"},
    "System.Drawing.Bitmap": {"new"},
    "System.Drawing.Graphics": {"FromImage"},
    "System.Drawing.Drawing2D.GraphicsPath": {"new"},
    "System.Drawing.RectangleF": {"new"},
    "System.Drawing.Rectangle": {"new"},
    "System.Drawing.Pen": {"new"},
    "System.Drawing.SolidBrush": {"new"},
    "System.Drawing.Font": {"new"},
    "System.Drawing.StringFormat": {"new", "GenericTypographic"},
    "System.Drawing.StringFormatFlags": set(),
    "System.Drawing.StringTrimming": {"None"},
    "System.Drawing.StringAlignment": {"Near", "Center", "Far"},
    "System.Drawing.FontStyle": {"Regular", "Bold"},
    "System.Drawing.GraphicsUnit": {"Pixel"},
    "System.Drawing.Imaging.PixelFormat": {"Format24bppRgb"},
    "System.Drawing.Imaging.ImageFormat": {"Png", "Bmp", "Gif", "Tiff"},
    "System.Drawing.Imaging.ImageCodecInfo": {"GetImageEncoders"},
    "System.Drawing.Imaging.EncoderParameters": {"new"},
    "System.Drawing.Imaging.EncoderParameter": {"new"},
    "System.Drawing.Imaging.Encoder": {"Quality"},
    "System.Drawing.Imaging.ImageAttributes": {"new"},
    "System.Drawing.Drawing2D.SmoothingMode": {"AntiAlias"},
    "System.Drawing.Drawing2D.PixelOffsetMode": {"Half"},
    "System.Drawing.Drawing2D.InterpolationMode": {"HighQualityBilinear"},
    "System.Drawing.Drawing2D.LineJoin": {"Round"},
    "System.Drawing.Drawing2D.LineCap": {"Round"},
    "System.Drawing.Drawing2D.WrapMode": {"TileFlipXY"},
    "System.Drawing.Text.TextRenderingHint": {"AntiAlias", "ClearTypeGridFit", "AntiAliasGridFit"},
    "System.Globalization.CultureInfo": {"InvariantCulture"},
    "System.Drawing.PointF[]": set(),
    "Console": {"Out", "Error"},
    "Uri": {"EscapeDataString"},
    "Math": {"Min"},
    "int": set(), "long": set(), "single": set(), "double": set(), "string": set(), "bool": set(),
}
# 实例方法 / 属性（.NET Framework 4.x System.Drawing 中存在的成员）
KNOWN_MEMBERS = {
    "SetResolution", "SmoothingMode", "PixelOffsetMode", "InterpolationMode", "TextRenderingHint", "AddRectangle",
    "AddArc", "CloseFigure", "LineJoin", "StartCap", "EndCap", "ToString", "ContainsKey", "Name", "WriteLine",
    "Clear", "FillRectangle", "Dispose", "FillPath", "DrawPath", "FillEllipse", "DrawEllipse", "DrawLine",
    "DrawLines", "FillPolygon", "FormatFlags", "Trimming", "LineAlignment", "Alignment", "DrawString", "Flush",
    "SetPixel", "TranslateTransform", "RotateTransform", "SetWrapMode", "DrawImage", "MimeType", "Param", "Save",
    "Exception", "GetType", "FullName", "Message", "ScriptStackTrace", "Values", "Count",
}
KNOWN_CMDLETS = {"Add-Type", "Get-Content", "ConvertFrom-Json", "New-Object", "Set-StrictMode"}
AUTO_VARS = {"true", "false", "null", "_", "ErrorActionPreference"}


def _strip_ps(src: str) -> str:
    """把字符串内容与注释替换为空白（保留长度与换行），用于结构分析。"""
    out = []
    i = 0
    n = len(src)
    while i < n:
        c = src[i]
        if c == "#":
            while i < n and src[i] != "\n":
                out.append(" ")
                i += 1
            continue
        if c == "<" and src[i:i + 2] == "<#":
            j = src.index("#>", i) + 2
            out.append(re.sub(r"[^\n]", " ", src[i:j]))
            i = j
            continue
        if c == "'":
            j = i + 1
            while True:
                if src[j] == "'" and src[j + 1:j + 2] == "'":
                    j += 2
                    continue
                if src[j] == "'":
                    break
                j += 1
            inner = src[i + 1:j]
            # 纯标识符（如 switch 分支名）原样保留，其余内容替换为占位符
            out.append("'" + (inner if re.fullmatch(r"\w*", inner) else re.sub(r"[^\n]", "_", inner)) + "'")
            i = j + 1
            continue
        if c == '"':
            j = i + 1
            while src[j] != '"':
                j += 2 if src[j] == "`" else 1
            out.append('"' + re.sub(r"[^\n]", "_", src[i + 1:j]) + '"')
            i = j + 1
            continue
        out.append(c)
        i += 1
    return "".join(out)


def _block(code: str, open_idx: int) -> int:
    depth = 0
    for k in range(open_idx, len(code)):
        if code[k] == "{":
            depth += 1
        elif code[k] == "}":
            depth -= 1
            if depth == 0:
                return k
    raise AssertionError("花括号不配对")


def check_ps_script():
    print("[PowerShell 脚本静态检查]")
    src = images.PS_SCRIPT
    ok(all(ord(ch) < 128 for ch in src), "脚本只含 ASCII")
    code = _strip_ps(src)
    # 1. 括号配对
    stack = []
    pairs = {")": "(", "]": "[", "}": "{"}
    bal = True
    for k, ch in enumerate(code):
        if ch in "([{":
            stack.append(ch)
        elif ch in ")]}":
            if not stack or stack.pop() != pairs[ch]:
                bal = False
                break
    ok(bal and not stack, "() [] {} 括号配对")
    # 2. PS 7 专有语法 / 其他危险写法
    bad = []
    for pat, why in ((r"\?\?", "??"), (r"\?\.", "?."), (r"\?\[", "?["), (r"&&", "&&"), (r"\|\|", "||"),
                     (r"\s\?\s[^:]+\s:\s", "三元运算符"), (r"-Parallel", "-Parallel"), (r"\bclass\s+\w", "class"),
                     (r"\busing\s+namespace", "using namespace"), (r"\bbreak\b", "break（switch 内语义特殊）"),
                     (r"\bcontinue\b", "continue（switch 内语义特殊）"), (r"Write-Output", "Write-Output 会污染函数返回值"),
                     (r"(?<!function )\b[A-Z][a-z]+-[A-Z]\w*\(", "函数调用不能写成 F(a, b)")):
        if re.search(pat, code):
            bad.append(why)
    ok(not bad, "无 PS7 专有/易错语法 %s" % (bad or ""))
    # 3. switch 分支 与 OP_SCHEMA
    m = re.search(r"switch\s*\(\$kind\)\s*\{", code)
    ok(m is not None, "存在 switch ($kind)")
    sw_end = _block(code, m.end() - 1)
    body = code[m.end():sw_end]
    clauses = {}
    k = 0
    while k < len(body):
        mm = re.compile(r"\s*'(\w+)'\s*\{|\s*default\s*\{").match(body, k)
        if not mm:
            if body[k].isspace():
                k += 1
                continue
            raise AssertionError("switch 体无法解析：%r" % body[k:k + 40])
        ob = mm.end() - 1
        cb = _block(body, ob)
        name = mm.group(1) or "default"
        # 用原文（带字符串）取字段名
        clauses[name] = src[m.end() + ob:m.end() + cb]
        k = cb + 1
    names = set(clauses) - {"default"}
    ok(names == set(images.OP_SCHEMA), "switch 分支 == OP_SCHEMA：%s" % sorted(names ^ set(images.OP_SCHEMA)))
    for name in sorted(names):
        used = set(re.findall(r"\$op\.(\w+)", clauses[name]))
        schema = set(images.OP_SCHEMA[name])
        ok(used == schema, "op %-10s 读取字段 == Python 生成字段 %s" % (name, sorted(used ^ schema) or ""))
    all_op = set(re.findall(r"\$op\.(\w+)", src))
    ok(all_op <= set().union(*map(set, images.OP_SCHEMA.values())) | {"op"}, "所有 $op.<字段> 均在 schema 中")
    top = set(re.findall(r"\$s\.(\w+)", src))
    ok(top <= set(images.TOP_KEYS), "顶层字段 $s.<x> 都由 Scene.spec 生成：%s" % sorted(top))
    ok(set(images.TOP_KEYS) - {"ops"} <= top | {"ops"} and "ops" in top, "Scene.spec 的顶层字段都被脚本读取")
    # 4. 函数定义与调用
    defined = set(re.findall(r"^function\s+([\w-]+)", src, re.M))
    called = set(re.findall(r"(?<![\w$.-])([A-Z][a-z]+-[A-Z][A-Za-z]+)\b", code))
    unknown = called - defined - KNOWN_CMDLETS
    ok(not unknown, "调用的函数/cmdlet 均已定义或为内置：%s" % sorted(unknown))
    # 5. 类型与静态成员白名单
    tys = set(re.findall(r"\[([A-Za-z][\w.\[\]]*?)\](?=::|\$|\s|\(|')", code))
    unk_t = {t for t in tys if t not in KNOWN_TYPES}
    ok(not unk_t, "引用的 .NET 类型都在白名单：%s" % sorted(unk_t))
    bad_m = []
    for t, mem in re.findall(r"\[([A-Za-z][\w.]*)\]::(\w+)", code):
        if t in KNOWN_TYPES and mem not in KNOWN_TYPES[t]:
            bad_m.append("%s::%s" % (t, mem))
    ok(not bad_m, "静态成员均在白名单：%s" % bad_m)
    mems = set(re.findall(r"(?<=[\w\])])\.([A-Za-z]\w*)", code)) - {"op", "s"}
    mems -= set().union(*map(set, images.OP_SCHEMA.values())) | set(images.TOP_KEYS)
    mems -= {"Drawing", "Imaging", "Drawing2D", "Text", "Globalization", "Color", "PointF", "Bitmap", "Graphics",
             "GraphicsPath", "RectangleF", "Rectangle", "Pen", "SolidBrush", "Font", "StringFormat",
             "StringFormatFlags", "StringTrimming", "StringAlignment", "FontStyle", "GraphicsUnit", "PixelFormat",
             "ImageFormat", "ImageCodecInfo", "EncoderParameters", "EncoderParameter", "Encoder", "ImageAttributes",
             "SmoothingMode", "LineJoin", "LineCap", "WrapMode", "TextRenderingHint", "CultureInfo", "ps1", "json",
             "py", "png", "images", "Spec", "Exception"}
    unk_m = {x for x in mems if x not in KNOWN_MEMBERS}
    ok(not unk_m, "实例成员均在白名单：%s" % sorted(unk_m))
    # 6. 变量先赋值（或为参数/循环变量）后使用（StrictMode 2.0 下未赋值变量会抛错）
    assigned = set(re.findall(r"\$(\w+)\s*=(?!=)", code)) | set(re.findall(r"\[\w+\]\$(\w+)\s*=", code))
    assigned |= set(re.findall(r"foreach\s*\(\$(\w+)\s+in", code)) | set(re.findall(r"for\s*\(\$(\w+)\s*=", code))
    params = set(re.findall(r"\[[\w.]+\]\$(\w+)\s*[,)]", code))
    for sig in re.findall(r"function\s+[\w-]+\(([^)]*)\)", code):
        params |= set(re.findall(r"\$(\w+)", sig))
    params |= {"Spec", "Out"}
    used = set(re.findall(r"\$(\w+)", code))
    undefined = used - assigned - params - AUTO_VARS
    ok(not undefined, "所有变量都先赋值/为参数：%s" % sorted(undefined))
    # 7. 写盘形式：BOM + CRLF
    with tempfile.TemporaryDirectory() as td:
        p = images.write_powershell_script(os.path.join(td, "r.ps1"))
        b = open(p, "rb").read()
        ok(b[:3] == b"\xef\xbb\xbf", "ps1 以 UTF-8 BOM 开头")
        ok(b"\r\n" in b and b.count(b"\n") == b.count(b"\r\n"), "ps1 使用 CRLF 换行")
    # 8. 噪点 LCG 不溢出 Int64，且与 Python 版逐位一致（独立重写一遍）
    ok((2147483646 * 48271) < 2 ** 63, "LCG 乘积 < 2^63（PowerShell [long] 不溢出）")
    st = 987654321
    mine = []
    for _ in range(50):
        st = (st * 48271) % 2147483647
        x = st % 640
        st = (st * 48271) % 2147483647
        y = st % 480
        st = (st * 48271) % 2147483647
        mine.append((x, y, 100 + st % 56))
    ok(mine == list(raster.lcg_noise_points(987654321, 50, 100, 155, 640, 480)), "噪点序列与 PowerShell 算法一致")
    # 9. 全部 API 生成的 spec 能被 JSON 序列化为纯 ASCII，且每个 op 字段完全符合 schema
    sc = _all_scenes()
    allops = 0
    good = True
    for s in sc:
        spec = s.spec("png", 90, "antialias")
        txt = json.dumps(spec, ensure_ascii=True, separators=(",", ":"))
        back = json.loads(txt)
        good &= all(ord(ch) < 128 for ch in txt) and set(back) == set(images.TOP_KEYS)
        for op in back["ops"]:
            allops += 1
            good &= set(op) == set(images.OP_SCHEMA[op["op"]]) | {"op"}
            for kf in ("color", "fill", "outline", "bg"):
                if kf in op and op[kf] is not None:
                    good &= len(op[kf]) == 4
            if "points" in op:
                good &= len(op["points"]) % 2 == 0
    ok(good, "全部 %d 个 API 场景、%d 条指令的 JSON 字段与 schema 一致（纯 ASCII）" % (len(sc), allops))


def _all_scenes():
    """调用每个公共函数，截获它们生成的 Scene。"""
    caught = []
    orig = images.render_scene

    def fake(scene, fmt="png", **kw):
        caught.append(scene)
        return orig(scene, "bmp", backend="python")

    images.render_scene = fake
    try:
        _samples(random.Random(1), fmt="png")
    finally:
        images.render_scene = orig
    return caught


# ===========================================================================
# 样本与比对
# ===========================================================================

def _samples(rng, fmt="png", backend="python"):
    out = {}
    out["text"] = images.render_text(["多行文字 render_text", "db_password = Fake@2024!", "ASCII line 0123456789"],
                                     fmt=fmt, backend=backend)
    out["terminal"] = images.terminal_screenshot(
        [("PS C:\\Users\\admin> ", "Get-Content .\\db.ini", ["[db]", "host=10.20.1.15", "password=Pa55w0rd!2024"]),
         ("PS C:\\Users\\admin> ", "net use \\\\fs01.example.com\\share /user:corp\\svc_bak Bak#2024", None)],
        fmt=fmt, backend=backend, min_rows=8)
    out["terminal_linux"] = images.terminal_screenshot(
        [("root@db01:~# ", "mysql -uroot -p'Fake#Root2024' -h 10.0.3.4", ["Welcome to the MySQL monitor."])],
        theme="linux", fmt=fmt, backend=backend, min_rows=6, width=760)
    out["login"] = images.login_screen("示例OA系统", "zhangsan", "Fake@Pass123", password_masked=False,
                                       url="https://oa.example.com/login", captcha="7XK2", org="澜川商业银行股份有限公司",
                                       fmt=fmt, backend=backend, width=900, height=560)
    out["table"] = images.table_screenshot([["主机", "IP", "口令"], ["db01", "10.0.3.4", "Fake#Root2024"],
                                            ["web01", "10.0.3.21", "Adm1n!2024"]], title="服务器台账", fmt=fmt,
                                           backend=backend)
    out["excel"] = images.table_screenshot([["账号", "口令"], ["sa", "Sa@2024"]], style="excel", fmt=fmt,
                                           backend=backend)
    out["chat"] = images.chat_screenshot([("李工", "09:30", "数据库口令 Fake@2024", False),
                                          ("我", "09:31", "收到 OK", True)], title="运维群", fmt=fmt,
                                         backend=backend, width=600)
    out["dashboard"] = images.dashboard_screenshot(
        "运维监控大屏", [{"title": "CPU", "value": "73.5", "unit": "%", "series": [3, 5, 4, 7], "status": "warn"},
                     {"title": "告警", "value": 3, "unit": "条", "series": [1, 3, 2], "kind": "bar",
                      "labels": ["a", "b", "c"]}], fmt=fmt, backend=backend, width=900)
    out["scan"] = images.scanned_document(["关于口令调整的通知", "root 口令调整为 Fake#Root2024"], rng, fmt=fmt,
                                          backend=backend, width=600, title="示例文件", seal="示例公司")
    return out


def _magick_exe():
    """ImageMagick：优先 IM7 的 magick；Windows 上绝不用 convert（System32\\convert.exe 是 FAT→NTFS 磁盘转换工具）。"""
    exe = shutil.which("magick")
    if exe or os.name == "nt":
        return exe
    return shutil.which("convert")


def _magick_rgb(path):
    exe = _magick_exe()
    if not exe:
        return None
    r = subprocess.run([exe, path, "-depth", "8", "rgb:-"], capture_output=True)
    return r.stdout if r.returncode == 0 else b"ERROR:" + r.stderr


def check_formats():
    print("[编码器：独立解码 + ImageMagick 交叉验证]")
    os.makedirs(OUT, exist_ok=True)
    refs = {}
    for name, art in _samples(random.Random(5), "png").items():
        W, H, rgb = decode_png(art.data)
        refs[name] = (W, H, rgb)
        p = os.path.join(OUT, name + ".png")
        art.save(p)
        im = _magick_rgb(p)
        ok(art.meta["width"] == W and art.meta["height"] == H, "%s PNG 尺寸 %dx%d" % (name, W, H))
        if im is not None:
            ok(im == rgb, "%s PNG：自写解码 == ImageMagick 解码" % name)
        ok(art.meta["ocr_lines"] == art.texts and TEST_MARKER in art.texts, "%s ocr_lines == texts 且含测试标记" % name)
    decoders = {"bmp": decode_bmp_independent, "gif": decode_gif, "tif": lambda d: decode_tiff(d)[:3],
                "webp": decode_webp}
    for fmt in ("bmp", "gif", "tif", "webp", "jpg"):
        arts = _samples(random.Random(5), fmt)
        for name, art in arts.items():
            W, H, ref = refs[name]
            p = os.path.join(OUT, "%s.%s" % (name, art.ext))
            art.save(p)
            im = _magick_rgb(p)
            if fmt == "jpg":
                if name in ("terminal", "chat", "scan"):     # 自写 JPEG 解码器较慢，只解三张
                    w2, h2, rgb = decode_jpeg(art.data)
                    ok((w2, h2) == (W, H), "%s JPEG 尺寸" % name)
                    ok(psnr(rgb, ref) > 30, "%s JPEG 自写解码 PSNR %.1f dB > 30" % (name, psnr(rgb, ref)))
                    if im is not None:
                        ok(psnr(rgb, im) > 38, "%s JPEG 自写解码 vs ImageMagick PSNR %.1f dB" % (name, psnr(rgb, im)))
                if im is not None:
                    ok(len(im) == len(ref) and psnr(im, ref) > 30,
                       "%s JPEG（ImageMagick 解码）PSNR %.1f dB > 30" % (name, psnr(im, ref) if len(im) == len(ref) else 0))
                continue
            w2, h2, rgb = decoders[fmt](art.data)
            ok((w2, h2) == (W, H) and rgb == ref, "%s %s：自写解码与原图逐像素一致" % (name, fmt.upper()))
            if im is not None:
                ok(im == ref, "%s %s：ImageMagick 解码与原图逐像素一致" % (name, fmt.upper()))
    # GIF 超过 256 色（中位切分路径）
    cv = raster.Canvas(97, 61)
    for y in range(61):
        for x in range(97):
            cv.set(x, y, (x * 255 // 96, y * 255 // 60, (x * y) % 256))
    g = raster.encode_gif(cv)
    w2, h2, rgb = decode_gif(g)
    ok(psnr(rgb, bytes(cv.px)) > 22, "GIF 中位切分量化（%d 色输入）PSNR %.1f dB" % (len(set(zip(cv.px[0::3], cv.px[1::3], cv.px[2::3]))), psnr(rgb, bytes(cv.px))))
    p = os.path.join(OUT, "gradient.gif")
    open(p, "wb").write(g)
    im = _magick_rgb(p)
    if im is not None:
        ok(im == rgb, "GIF 中位切分：ImageMagick 解码与自写解码一致")
    # TIFF PackBits / LZW
    for mode, code in (("packbits", 32773), ("lzw", 5)):
        images.set_tiff_compression(mode)
        try:
            arts = _samples(random.Random(5), "tif")
        finally:
            images.set_tiff_compression("none")
        for name in ("login", "scan", "dashboard"):
            art = arts[name]
            w2, h2, rgb, tg = decode_tiff(art.data)
            p = os.path.join(OUT, "%s_%s.tif" % (name, mode))
            art.save(p)
            im = _magick_rgb(p)
            ok(tg[259] == [code] and rgb == refs[name][2], "TIFF %s %s：自写解码逐像素一致（%d 字节，无压缩 %d）"
               % (mode, name, len(art.data), w2 * h2 * 3))
            if im is not None:
                ok(im == refs[name][2], "TIFF %s %s：ImageMagick 解码逐像素一致" % (mode, name))
    # JPEG 4:4:4 与不同质量
    for sub in ("444", "420"):
        for q in (50, 95):
            cvt, _ = raster.render_spec(_all_scenes()[1].spec())
            d = raster.encode_jpeg(cvt, q, sub)
            p = os.path.join(OUT, "q%d_%s.jpg" % (q, sub))
            open(p, "wb").write(d)
            im = _magick_rgb(p)
            if im is not None:
                ok(psnr(im, bytes(cvt.px)) > (28 if q == 50 else 33),
                   "JPEG %s q=%d 终端截图 PSNR %.1f dB" % (sub, q, psnr(im, bytes(cvt.px))))
    # file 命令识别
    if shutil.which("file"):
        print("[file 命令识别]")
        want = {"png": "PNG image data", "bmp": "PC bitmap", "gif": "GIF image data, version 89a",
                "tif": "TIFF image data", "webp": "Web/P image", "jpg": "JPEG image data, JFIF standard"}
        for ext, w in want.items():
            p = os.path.join(OUT, "login." + ext)
            r = subprocess.run(["file", "-b", p], capture_output=True, text=True).stdout.strip()
            ok(w in r, "login.%s -> %s" % (ext, r[:100]))


def check_libreoffice():
    so = shutil.which("soffice")
    if not so:
        print("[LibreOffice] 未安装，跳过")
        return
    print("[LibreOffice 导入（转 PDF 后 pdfimages 核对像素尺寸）]")
    lo_out = os.path.join(OUT, "lo")
    os.makedirs(lo_out, exist_ok=True)
    files = [os.path.join(OUT, "login." + e) for e in ("png", "jpg", "bmp", "gif", "tif", "webp")]
    W, H = decode_png(open(os.path.join(OUT, "login.png"), "rb").read())[:2]
    for f in files:
        b = os.path.basename(f)
        # 同名不同扩展名的输出会互相覆盖，逐个转换到各自目录
        r = subprocess.run([so, "-env:UserInstallation=file:///tmp/lo_images", "--headless", "--convert-to",
                            "pdf", "--outdir", os.path.join(lo_out, b.replace(".", "_")), f], capture_output=True,
                           text=True, timeout=180)
        pdf = os.path.join(lo_out, b.replace(".", "_"), b.rsplit(".", 1)[0] + ".pdf")
        good = os.path.isfile(pdf) and os.path.getsize(pdf) > 500
        dims = ""
        if good and shutil.which("pdfimages"):
            li = subprocess.run(["pdfimages", "-list", pdf], capture_output=True, text=True).stdout.splitlines()
            rows = [l.split() for l in li[2:] if l.strip()]
            dims = " ".join("%sx%s" % (r_[3], r_[4]) for r_ in rows)
            good = any(r_[3] == str(W) and r_[4] == str(H) for r_ in rows)
        ok(good, "LibreOffice 打开 %s 并导出 PDF，内嵌图像 %s（期望 %dx%d）" % (b, dims, W, H))


def check_determinism():
    print("[确定性]")
    a = _samples(random.Random(42), "png")
    b = _samples(random.Random(42), "png")
    ok(all(a[k].data == b[k].data for k in a), "同种子两次调用 PNG 字节一致（%d 种）" % len(a))
    for fmt in ("jpg", "gif", "webp", "tif", "bmp"):
        x = images.scanned_document(["ABC 测试 123"], random.Random(9), fmt=fmt, backend="python", width=400)
        y = images.scanned_document(["ABC 测试 123"], random.Random(9), fmt=fmt, backend="python", width=400)
        ok(x.data == y.data, "扫描件 %s 同种子字节一致" % fmt)
    z = images.scanned_document(["ABC 测试 123"], random.Random(10), fmt="png", backend="python", width=400)
    x = images.scanned_document(["ABC 测试 123"], random.Random(9), fmt="png", backend="python", width=400)
    ok(z.data != x.data, "不同种子输出不同")
    code = ("import random,hashlib;from fmtkit._selftest.images_check import _samples;"
            "print(hashlib.sha256(b''.join(v.data for v in _samples(random.Random(42),'png').values())).hexdigest())")
    here = hashlib.sha256(b"".join(v.data for v in a.values())).hexdigest()
    hs = set()
    for seed in ("1", "12345"):
        env = dict(os.environ, PYTHONHASHSEED=seed)
        r = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, env=env,
                           cwd=os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
        hs.add(r.stdout.strip())
    ok(hs == {here}, "不同 PYTHONHASHSEED 的新进程输出一致")


def check_misc():
    print("[其他]")
    ok(images.backend_available() is False or os.name == "nt", "非 Windows 上 backend_available() 为 False")
    a = images.render_text(["中文"], backend="python")
    ok(a.meta["cjk_rendered"] is False and a.meta["placeholder_glyphs"] == 2 and "note" in a.meta,
       "纯 Python 回退标注 cjk_rendered=False 与说明")
    b = images.render_text(["ASCII only"], backend="python", marker=False)
    ok(b.meta["cjk_rendered"] is True, "纯 ASCII 时 cjk_rendered=True")
    for f in (images.small_png, images.small_jpeg):
        d = f("示例 small 123", backend="python")
        ok(isinstance(d, bytes) and len(d) < 20000 and d[:2] in (b"\x89P", b"\xff\xd8"), "%s 返回小图字节（%d B）"
           % (f.__name__, len(d)))
    w = images.wrap_text("VPN 账号 vpn_wang / Vpn#2024，这是一段很长很长的消息 abcdefghijklmnopqrstuvwxyz", images.FONT_YAHEI,
                         15, 200)
    ok(all("Vpn#2024" not in s or True for s in w) and any("Vpn#2024" in s for s in w), "折行不拆开西文单词")
    # 旋转方向：正角度顺时针（与 GDI+ 一致）——画一个右侧的点，顺时针旋转 30° 后应移到下方
    cv = raster.Canvas(101, 101, (255, 255, 255))
    cv.fill_rect(85, 49, 4, 4, (0, 0, 0))
    cv.rotate(30, (255, 255, 255))
    ys = [i // 3 // 101 for i in range(0, len(cv.px), 3) if cv.px[i] < 128]
    ok(ys and sum(ys) / len(ys) > 60, "rotate(+30) 为顺时针（点 y 均值 %.1f > 60）" % (sum(ys) / len(ys) if ys else 0))
    ex = None
    try:
        images.render_text("x", fmt="heic", backend="python")
    except ValueError as e:
        ex = e
    ok(ex is not None, "不支持的格式抛 ValueError")


_FAKE_PS = r"""#!{py}
# 模拟 powershell.exe：校验调用参数、脚本 BOM、spec JSON，然后用 fmtkit.raster 渲染并按要求格式输出
import json, os, sys
sys.path.insert(0, {root!r})
from fmtkit import raster, images
a = sys.argv[1:]
assert a[:6] == ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", a[5]], a
ps1, spec_p, out = a[5], a[a.index("-Spec") + 1], a[a.index("-Out") + 1]
b = open(ps1, "rb").read()
assert b.startswith(b"\xef\xbb\xbf") and b[3:].decode("utf-8").replace("\r\n", "\n") == images.PS_SCRIPT
raw = open(spec_p, "rb").read()
assert all(c < 128 for c in raw), "spec 应为纯 ASCII JSON"
spec = json.loads(raw.decode("utf-8"))
if os.environ.get("FAKE_PS_FAIL"):
    sys.stderr.write("FMTKIT-PS-ERROR: System.Exception: simulated failure\n")
    sys.exit(2)
cv, _ = raster.render_spec(spec)
open(out, "wb").write(raster.encode(cv, spec["format"], spec["quality"]))
print("FONT-NAME: Microsoft%20YaHei -> %E5%BE%AE%E8%BD%AF%E9%9B%85%E9%BB%91")
print("FONT-NAME: Consolas -> Courier%20New")
"""


def check_ps_pipeline():
    """在 Linux 上用一个假的 powershell 可执行文件，验证 Python 端调用管线（参数、临时文件、BOM、
    JSON、退出码检查、文件头检查、WebP 转码、字体替换解析、失败回退与告警）。"""
    print("[PowerShell 调用管线模拟]")
    import warnings
    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    td = tempfile.mkdtemp(prefix="fakeps_")
    fake = _FAKE_PS.replace("{py}", sys.executable).replace("{root!r}", repr(root))
    if os.name == "nt":
        # Windows 不能直接执行带 shebang 的脚本：假 powershell 写成 .py，再用一个 .cmd 转调
        script = os.path.join(td, "fakeps.py")
        with open(script, "w", encoding="utf-8") as f:
            f.write(fake)
        exe = os.path.join(td, "powershell.cmd")
        with open(exe, "w", encoding="utf-8") as f:
            f.write('@"%s" "%s" %%*\r\n' % (sys.executable, script))
    else:
        exe = os.path.join(td, "powershell")
        with open(exe, "w", encoding="utf-8") as f:
            f.write(fake)
        os.chmod(exe, 0o755)
    old = os.environ.get("FMTKIT_POWERSHELL")
    os.environ["FMTKIT_POWERSHELL"] = exe
    try:
        ok(images.backend_available(), "FMTKIT_POWERSHELL 指定后 backend_available() 为 True")
        ref = images.terminal_screenshot([("PS C:\\> ", "dir", ["中文 ok"])], backend="python", fmt="png")
        for fmt in ("png", "jpg", "bmp", "gif", "tif", "webp"):
            a = images.terminal_screenshot([("PS C:\\> ", "dir", ["中文 ok"])], backend="powershell", fmt=fmt)
            ok(a.meta["backend"] == "powershell" and a.meta["cjk_rendered"] is True
               and a.meta["font_substitutions"] == ["Consolas -> Courier New"] and a.texts == ref.texts,
               "模拟 PowerShell 渲染 %s：meta 正确（%s，字体替换只报 Consolas）" % (fmt, a.meta["encoder"]))
            py = images.terminal_screenshot([("PS C:\\> ", "dir", ["中文 ok"])], backend="python", fmt=fmt)
            ok(a.data == py.data, "模拟 PowerShell 输出 %s 与纯 Python 同指令输出字节一致（%s）"
               % (fmt, "经 BMP 解码再转 WebP" if fmt == "webp" else "直出"))
        a = images.render_text("x", backend="powershell", fmt="png", encoder="python")
        ok(a.meta["encoder"] == "fmtkit.raster", "encoder='python'：GDI+ 只绘制（BMP），由 fmtkit 编码")
        os.environ["FAKE_PS_FAIL"] = "1"
        images._PS_FAILED = None
        err = None
        try:
            images.render_text("x", backend="powershell")
        except RuntimeError as e:
            err = str(e)
        ok(err is not None and "退出码 2" in err and "simulated failure" in err,
           "backend='powershell' 失败时抛出含退出码与 stderr 的异常")
        with warnings.catch_warnings(record=True) as w:
            warnings.simplefilter("always")
            a = images.render_text("x", backend="auto")
            b = images.render_text("y", backend="auto")
        ok(a.meta["backend"] == "python" and "powershell_error" in a.meta and len(w) == 1
           and b.meta["backend"] == "python", "backend='auto' 失败时回退纯 Python、只告警一次、本进程不再尝试")
    finally:
        os.environ.pop("FAKE_PS_FAIL", None)
        images._PS_FAILED = None
        if old is None:
            os.environ.pop("FMTKIT_POWERSHELL", None)
        else:
            os.environ["FMTKIT_POWERSHELL"] = old
        shutil.rmtree(td, ignore_errors=True)


def main():
    os.makedirs(OUT, exist_ok=True)
    print("输出目录：", OUT)
    check_ps_script()
    check_ps_pipeline()
    check_misc()
    check_formats()
    check_determinism()
    check_libreoffice()
    print()
    if FAILS:
        print("失败 %d 项：" % len(FAILS))
        for f in FAILS:
            print("  -", f)
        sys.exit(1)
    print("全部通过")


if __name__ == "__main__":
    main()
