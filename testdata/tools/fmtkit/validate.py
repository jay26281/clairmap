"""行业测试数据目录校验器：python -m fmtkit.validate <行业目录> [--json] [--allow-unlisted] [--skip-unavailable]

这是防止"偷工减料"的关卡：manifest 合规、文件格式完整、埋设值真实存在、测试标记齐全，
任何一项不满足都以非零退出码结束并逐条列出问题。

所有字段名、代码表、阈值都来自 fmtkit.conventions.CONV（可被 conventions.json 覆盖）；
格式清单来自 fmtkit.appendix_b；文本抽取与格式读取来自 fmtkit.extract（独立实现，不复用写入器代码）。

实体类型的取值检查走登记表 ENTITY_CHECKS（默认拒绝）：conventions.ALL_ENTITY_TYPES 的 62 个类型各有一个检查函数，
同时算出来源级别 fictional_grade（A / B / C / N，只作记录）；登记表与类型清单不一致时报内部错误，不在清单里的类型照旧报错。
D28（ADR-0031）之后：号码类与标识类只核对格式有效性（长度、字符集、校验位、年份与区划的合理范围、号段格式），
不再要求测试标记段，已带标记的值（7e57、2099、TAC 00、MCC 001、000 前导、99 区划段等）格式同样有效，照旧通过；
名称类须虚构，可访问目标（URL、域名、IP、Webhook、仓库地址等）只用保留范围，真实应用深链 scheme 一律拒绝。

函数接口：
    report = validate_dir(path, allow_unlisted=False, skip_unavailable=False)
    report.ok            # 是否全部通过（无 error）
    report.problems      # [Problem(path, category, detail, severity)]
    report.summary()     # 汇总 dict
    problem, grade = check_entity(类型, value, normalized=None)   # 单个埋设值的取值检查与来源分级
"""
from __future__ import annotations

import argparse
import base64
import functools
import io
import json
import os
import re
import struct
import sys
import unicodedata
import zipfile
import zlib
from dataclasses import dataclass, field, asdict
from pathlib import Path, PurePosixPath
from typing import Callable, Dict, List, Optional, Tuple
from urllib.parse import parse_qsl, urlsplit

from . import appendix_b as AB
from . import extract as X
from .conventions import (ALL_ENTITY_TYPES, CONV, FICTIONAL_GRADES, NAMESPACE_PREFIXES, OFFICIAL_EXAMPLE_APP_IDS,
                          PLATFORM_LABEL_WORDS, PROVINCE_CODES, REAL_APP_SCHEME_PREFIXES, REAL_APP_SCHEMES,
                          REAL_NAME_BLACKLIST, REAL_PACKAGE_ORGS, STANDARD_URL_SCHEMES, unit_abbreviations,
                          unit_markers, unit_pinyins)

__all__ = ["Problem", "Report", "validate_dir", "check_structure", "check_entity", "registry_problem",
           "ENTITY_CHECKS", "NO_EXTRA_CHECK_TYPES", "main"]


# ===========================================================================
# 结果
# ===========================================================================

@dataclass
class Problem:
    path: str
    category: str
    detail: str
    severity: str = "error"   # error | warning

    def line(self) -> str:
        tag = "错误" if self.severity == "error" else "警告"
        return "[%s] %s | %s | %s" % (tag, self.path or "<manifest>", self.category, self.detail)


@dataclass
class Report:
    root: str
    problems: List[Problem] = field(default_factory=list)
    files: int = 0
    total_bytes: int = 0
    planted_total: int = 0
    planted_verified: int = 0
    planted_ocr: int = 0
    planted_skipped: List[dict] = field(default_factory=list)
    unverifiable: List[dict] = field(default_factory=list)
    notes: List[dict] = field(default_factory=list)
    per_file: Dict[str, dict] = field(default_factory=dict)
    coverage_checked: bool = False
    grades: Dict[str, int] = field(default_factory=dict)       # 埋设值按 fictional_grade 的计数（只进 --json，不进汇总行）

    def add(self, path: str, category: str, detail: str, severity: str = "error") -> None:
        for p in self.problems:
            if p.path == path and p.category == category and p.detail == detail:
                return
        self.problems.append(Problem(path, category, detail, severity))

    @property
    def errors(self) -> List[Problem]:
        return [p for p in self.problems if p.severity == "error"]

    @property
    def warnings(self) -> List[Problem]:
        return [p for p in self.problems if p.severity != "error"]

    @property
    def ok(self) -> bool:
        return not self.errors

    def summary(self) -> dict:
        return {
            "root": self.root, "ok": self.ok, "files": self.files, "total_bytes": self.total_bytes,
            "planted_total": self.planted_total, "planted_verified": self.planted_verified,
            "planted_verified_by_ocr_text": self.planted_ocr,
            "errors": len(self.errors), "warnings": len(self.warnings),
        }

    def to_json(self) -> dict:
        return {"summary": self.summary(), "problems": [asdict(p) for p in self.problems],
                "unverifiable": self.unverifiable, "fictional_grades": dict(sorted(self.grades.items())),
                "notes": self.notes, "files": self.per_file}

    def render(self) -> str:
        out = []
        for p in sorted(self.problems, key=lambda p: (p.severity != "error", p.path, p.category)):
            out.append(p.line())
        s = self.summary()
        out.append("")
        out.append("汇总：文件 %d 个（%.1f KB），埋设值 %d 个：已核验 %d（其中依据 ocr_text %d）；错误 %d，警告 %d。%s" % (
            s["files"], s["total_bytes"] / 1024.0, s["planted_total"], s["planted_verified"], s["planted_verified_by_ocr_text"],
            s["errors"], s["warnings"], "通过" if self.ok else "未通过"))
        return "\n".join(out)


# ===========================================================================
# 结构检查
# ===========================================================================

def _png(data: bytes) -> List[str]:
    p: List[str] = []
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        return ["PNG 签名错误"]
    pos = 8
    first = True
    seen_iend = False
    idat = bytearray()
    ihdr = None
    last_type = None
    idat_done = False
    while pos < len(data):
        if pos + 8 > len(data):
            p.append("PNG 块头截断")
            break
        ln, typ = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + ln]
        crc = data[pos + 8 + ln:pos + 12 + ln]
        if len(body) < ln or len(crc) < 4:
            p.append("PNG 块 %r 截断" % typ)
            break
        if zlib.crc32(typ + body) != struct.unpack(">I", crc)[0]:
            p.append("PNG 块 %s CRC 错误" % typ.decode("latin-1"))
        if first and typ != b"IHDR":
            p.append("PNG 第一个块不是 IHDR")
        if typ == b"IHDR":
            if ln != 13:
                p.append("IHDR 长度应为 13")
            else:
                ihdr = struct.unpack(">IIBBBBB", body)
                w, h, bd, ct, cm, fm, il = ihdr
                if w == 0 or h == 0:
                    p.append("PNG 宽高为 0")
                ok = {0: (1, 2, 4, 8, 16), 2: (8, 16), 3: (1, 2, 4, 8), 4: (8, 16), 6: (8, 16)}
                if ct not in ok or bd not in ok[ct]:
                    p.append("PNG 位深 %d / 颜色类型 %d 组合非法" % (bd, ct))
                if cm != 0 or fm != 0 or il not in (0, 1):
                    p.append("PNG 压缩/滤波/交错方法非法")
        if typ == b"IDAT":
            if idat_done:
                p.append("PNG 的 IDAT 块不连续")
            idat += body
        elif last_type == b"IDAT":
            idat_done = True
        if typ == b"IEND":
            seen_iend = True
            if ln != 0:
                p.append("IEND 长度应为 0")
            if pos + 12 + ln != len(data):
                p.append("IEND 之后还有 %d 字节多余数据" % (len(data) - pos - 12 - ln))
            break
        last_type = typ
        first = False
        pos += 12 + ln
    if not seen_iend:
        p.append("PNG 缺少 IEND")
    if not idat:
        p.append("PNG 缺少 IDAT")
    elif ihdr:
        try:
            raw = zlib.decompress(bytes(idat))
            w, h, bd, ct, _cm, _fm, il = ihdr
            ch = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}.get(ct, 1)
            if il == 0:
                exp = h * (1 + (w * ch * bd + 7) // 8)
                if len(raw) != exp:
                    p.append("PNG 像素数据长度 %d ≠ 期望 %d" % (len(raw), exp))
                else:
                    rl = 1 + (w * ch * bd + 7) // 8
                    if any(raw[i * rl] > 4 for i in range(h)):
                        p.append("PNG 扫描行滤波类型非法")
        except zlib.error as e:
            p.append("PNG IDAT 解压失败：%s" % e)
    return p


def _jpeg(data: bytes) -> List[str]:
    p: List[str] = []
    if data[:2] != b"\xff\xd8":
        return ["JPEG 缺少 SOI"]
    pos = 2
    sof = False
    sos = False
    n = len(data)
    while pos < n:
        if data[pos] != 0xFF:
            p.append("JPEG 段标记错位（偏移 %d）" % pos)
            break
        while pos < n and data[pos] == 0xFF:
            pos += 1
        if pos >= n:
            break
        m = data[pos]
        pos += 1
        if m == 0xD9:
            if pos != n:
                p.append("JPEG EOI 之后还有 %d 字节" % (n - pos))
            return p + ([] if sof else ["JPEG 缺少 SOF 帧头"]) + ([] if sos else ["JPEG 缺少 SOS 扫描"])
        if m in (0x01,) or 0xD0 <= m <= 0xD7:
            continue
        if pos + 2 > n:
            p.append("JPEG 段长度截断")
            break
        ln = struct.unpack(">H", data[pos:pos + 2])[0]
        if ln < 2 or pos + ln > n:
            p.append("JPEG 段 FF%02X 长度非法" % m)
            break
        if 0xC0 <= m <= 0xCF and m not in (0xC4, 0xC8, 0xCC):
            sof = True
            if ln >= 8:
                _bp, h, w = struct.unpack(">BHH", data[pos + 2:pos + 7])
                if w == 0:
                    p.append("JPEG 宽度为 0")
        pos += ln
        if m == 0xDA:
            sos = True
            if not sof:
                p.append("JPEG 在 SOF 之前出现 SOS")
            # 熵编码数据：直到遇到非 RST、非 0x00 的标记
            while pos < n - 1:
                if data[pos] == 0xFF and data[pos + 1] != 0x00 and not (0xD0 <= data[pos + 1] <= 0xD7) and data[pos + 1] != 0xFF:
                    break
                pos += 1
            if pos >= n - 1:
                p.append("JPEG 扫描数据后没有 EOI")
                return p
    p.append("JPEG 缺少 EOI")
    return p


def _gif(data: bytes) -> List[str]:
    if data[:6] not in (b"GIF87a", b"GIF89a"):
        return ["GIF 签名错误"]
    p: List[str] = []
    w, h, fl = struct.unpack("<HHB", data[6:11])
    if w == 0 or h == 0:
        p.append("GIF 逻辑屏幕宽高为 0")
    pos = 13
    if fl & 0x80:
        pos += 3 * (2 << (fl & 7))
    images = 0

    def skip_sub(q):
        while q < len(data):
            b = data[q]
            q += 1
            if b == 0:
                return q
            q += b
        return -1
    while pos < len(data):
        b = data[pos]
        if b == 0x3B:
            if pos + 1 != len(data):
                p.append("GIF 结束符之后还有 %d 字节" % (len(data) - pos - 1))
            if not images:
                p.append("GIF 没有图像块")
            return p
        if b == 0x21:
            pos = skip_sub(pos + 2)
        elif b == 0x2C:
            images += 1
            if pos + 10 > len(data):
                break
            lf = data[pos + 9]
            pos += 10
            if lf & 0x80:
                pos += 3 * (2 << (lf & 7))
            pos = skip_sub(pos + 1)
        else:
            p.append("GIF 未知块 0x%02X（偏移 %d）" % (b, pos))
            return p
        if pos < 0:
            break
    p.append("GIF 缺少结束符 0x3B 或块截断")
    return p


def _bmp(data: bytes) -> List[str]:
    p: List[str] = []
    if data[:2] != b"BM" or len(data) < 30:
        return ["BMP 签名错误或过短"]
    fsize, _r, off, dib = struct.unpack("<IIII", data[2:18])
    if fsize != len(data):
        p.append("BMP 文件头大小字段 %d ≠ 实际 %d" % (fsize, len(data)))
    if dib not in (12, 40, 52, 56, 64, 108, 124):
        p.append("BMP DIB 头大小 %d 非法" % dib)
        return p
    if dib == 12:
        w, h, planes, bpp = struct.unpack("<HHHH", data[18:26])
        comp = 0
    else:
        w, h, planes, bpp, comp = struct.unpack("<iiHHI", data[18:34])
    if planes != 1:
        p.append("BMP planes 应为 1")
    if bpp not in (1, 4, 8, 16, 24, 32):
        p.append("BMP 位深 %d 非法" % bpp)
    if w == 0 or h == 0:
        p.append("BMP 宽高为 0")
    if off >= len(data):
        p.append("BMP 像素偏移超出文件")
    elif comp in (0, 3) and bpp in (1, 4, 8, 16, 24, 32):
        row = ((abs(w) * bpp + 31) // 32) * 4
        if len(data) - off < row * abs(h):
            p.append("BMP 像素数据不足（%d < %d）" % (len(data) - off, row * abs(h)))
    return p


def _tiff(data: bytes) -> List[str]:
    p: List[str] = []
    if data[:4] == b"II*\x00":
        e = "<"
    elif data[:4] == b"MM\x00*":
        e = ">"
    else:
        return ["TIFF 头错误"]
    off = struct.unpack(e + "I", data[4:8])[0]
    seen = set()
    sizes = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 6: 1, 7: 1, 8: 2, 9: 4, 10: 8, 11: 4, 12: 8, 16: 8}
    nifd = 0
    while off:
        if off in seen or off + 2 > len(data):
            p.append("TIFF IFD 偏移无效或成环（%d）" % off)
            break
        seen.add(off)
        nifd += 1
        n = struct.unpack(e + "H", data[off:off + 2])[0]
        if off + 2 + 12 * n + 4 > len(data):
            p.append("TIFF IFD 截断")
            break
        tags = {}
        for i in range(n):
            ent = data[off + 2 + 12 * i:off + 14 + 12 * i]
            tag, typ, cnt = struct.unpack(e + "HHI", ent[:8])
            if typ not in sizes:
                p.append("TIFF 标签 %d 类型 %d 非法" % (tag, typ))
                continue
            sz = sizes[typ] * cnt
            if sz > 4:
                vo = struct.unpack(e + "I", ent[8:12])[0]
                if vo + sz > len(data):
                    p.append("TIFF 标签 %d 数据越界" % tag)
                    continue
                raw = data[vo:vo + sz]
            else:
                raw = ent[8:8 + sz]
            if typ in (3, 4) and cnt <= 100000:
                fmt = e + ("H" if typ == 3 else "I") * cnt
                tags[tag] = struct.unpack(fmt, raw[:sizes[typ] * cnt])
        for need in (256, 257):
            if need not in tags:
                p.append("TIFF IFD 缺少必需标签 %d" % need)
        so, sc = tags.get(273) or tags.get(324), tags.get(279) or tags.get(325)
        if not so or not sc:
            p.append("TIFF 缺少条带/图块偏移或字节数")
        elif len(so) != len(sc):
            p.append("TIFF 条带偏移与字节数个数不一致")
        else:
            for a, b in zip(so, sc):
                if a + b > len(data):
                    p.append("TIFF 图像数据越界")
                    break
        off = struct.unpack(e + "I", data[off + 2 + 12 * n:off + 6 + 12 * n])[0]
    if not nifd:
        p.append("TIFF 没有 IFD")
    return p


def _webp(data: bytes) -> List[str]:
    p: List[str] = []
    if data[:4] != b"RIFF" or data[8:12] != b"WEBP":
        return ["WebP RIFF 头错误"]
    rs = struct.unpack("<I", data[4:8])[0]
    if rs + 8 != len(data):
        p.append("RIFF 大小字段 %d+8 ≠ 文件长度 %d" % (rs, len(data)))
    pos = 12
    first = None
    while pos + 8 <= len(data):
        ct, cl = struct.unpack("<4sI", data[pos:pos + 8])
        if first is None:
            first = ct
        if pos + 8 + cl > len(data):
            p.append("WebP 块 %r 越界" % ct)
            break
        body = data[pos + 8:pos + 8 + cl]
        if ct == b"VP8L" and body[:1] != b"\x2f":
            p.append("VP8L 签名错误")
        if ct == b"VP8 " and body[3:6] != b"\x9d\x01\x2a":
            p.append("VP8 帧起始码错误")
        pos += 8 + cl + (cl & 1)
    if first not in (b"VP8 ", b"VP8L", b"VP8X"):
        p.append("WebP 第一个块不是 VP8/VP8L/VP8X")
    return p


def _parse_xml(data: bytes):
    try:
        return X.xml_parse(data), None
    except Exception as e:  # noqa: BLE001
        return None, str(e)


def _resolve(base_dir: str, target: str) -> str:
    target = target.split("#", 1)[0]
    if target.startswith("/"):
        parts = target[1:].split("/")
    else:
        parts = (base_dir.split("/") if base_dir else []) + target.split("/")
    out: List[str] = []
    for s in parts:
        if s in ("", "."):
            continue
        if s == "..":
            if out:
                out.pop()
            continue
        out.append(s)
    return "/".join(out)


def _rels_source(rels_name: str) -> Tuple[str, str]:
    """'word/_rels/document.xml.rels' → ('word/document.xml', 'word')"""
    d, f = (rels_name.rsplit("/", 1) if "/" in rels_name else ("", rels_name))
    d = d[:-len("_rels")].rstrip("/") if d.endswith("_rels") else d
    src = (d + "/" if d else "") + f[:-5]
    return src, d


MAIN_CT = {
    "docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
    "docm": "application/vnd.ms-word.document.macroEnabled.main+xml",
    "xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
    "xlsm": "application/vnd.ms-excel.sheet.macroEnabled.main+xml",
    "pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
    "pptm": "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
    "vsdx": "application/vnd.ms-visio.drawing.main+xml",
    "vsdm": "application/vnd.ms-visio.drawing.macroEnabled.main+xml",
}
MAIN_PART = {"docx": "word/document.xml", "docm": "word/document.xml", "xlsx": "xl/workbook.xml",
             "xlsm": "xl/workbook.xml", "pptx": "ppt/presentation.xml", "pptm": "ppt/presentation.xml",
             "vsdx": "visio/document.xml", "vsdm": "visio/document.xml"}
CT_VBA = "application/vnd.ms-office.vbaProject"


def _zip_basic(data: bytes, password: Optional[str]) -> Tuple[Optional[Dict[str, bytes]], List[str], list]:
    probs: List[str] = []
    try:
        zf = zipfile.ZipFile(io.BytesIO(data))
        infos = zf.infolist()
        zf.close()
    except zipfile.BadZipFile as e:
        return None, ["zip 无法打开：%s" % e], []
    probs.extend(X.zip_structure_problems(data))
    pp: List[Tuple[str, str]] = []
    mem = X.read_zip_members(data, password, pp)
    for cat, det in pp:
        probs.append(det)
    parts = {}
    for name, info, d in mem:
        if not info.is_dir() and d is not None:
            parts[name] = d
    return parts, probs, infos


def check_ooxml(data: bytes, kind: str, password: Optional[str] = None) -> List[str]:
    parts, probs, infos = _zip_basic(data, password)
    if parts is None:
        return probs
    names = set(parts)
    lower = {}
    for n in names:
        if n.lower() in lower:
            probs.append("OPC 部件名大小写不敏感重复：%s / %s" % (lower[n.lower()], n))
        lower[n.lower()] = n
        if n.startswith("/") or "\\" in n:
            probs.append("非法部件名：%s" % n)
    if "[Content_Types].xml" not in names:
        return probs + ["缺少 [Content_Types].xml"]
    ct, err = _parse_xml(parts["[Content_Types].xml"])
    if ct is None:
        return probs + ["[Content_Types].xml 不是良好格式：%s" % err]
    defaults, overrides = {}, {}
    for el in ct:
        ln = X._local(el.tag)
        if ln == "Default":
            defaults[el.attrib.get("Extension", "").lower()] = el.attrib.get("ContentType", "")
        elif ln == "Override":
            overrides[el.attrib.get("PartName", "").lstrip("/").lower()] = el.attrib.get("ContentType", "")
    for o in overrides:
        if o not in lower:
            probs.append("[Content_Types].xml 的 Override 指向不存在的部件 /%s" % o)

    def ctype(n):
        if n.lower() in overrides:
            return overrides[n.lower()]
        ext = n.rsplit(".", 1)[-1].lower() if "." in n.rsplit("/", 1)[-1] else ""
        return defaults.get(ext)
    for n in sorted(names):
        if n == "[Content_Types].xml" or n.endswith("/"):
            continue
        if ctype(n) is None:
            probs.append("部件 %s 没有内容类型（既无 Default 扩展名也无 Override）" % n)
    # XML 良好格式
    for n in sorted(names):
        c = ctype(n) or ""
        if n.endswith((".xml", ".rels")) or c.endswith("+xml") or c.endswith("/xml"):
            _r, err = _parse_xml(parts[n])
            if err:
                probs.append("XML 部件 %s 不是良好格式：%s" % (n, err))
    # 关系
    rels_map: Dict[str, List[dict]] = {}
    if "_rels/.rels" not in names:
        probs.append("缺少 _rels/.rels")
    for n in sorted(names):
        if not n.endswith(".rels"):
            continue
        src, base = _rels_source(n)
        if n != "_rels/.rels" and src not in names:
            probs.append("关系部件 %s 的源部件 %s 不存在" % (n, src))
        root, err = _parse_xml(parts[n])
        if root is None:
            continue
        ids = set()
        lst = []
        for el in root:
            if X._local(el.tag) != "Relationship":
                continue
            rid = el.attrib.get("Id")
            if not rid:
                probs.append("%s 中有缺少 Id 的关系" % n)
            elif rid in ids:
                probs.append("%s 中关系 Id 重复：%s" % (n, rid))
            ids.add(rid)
            tgt = el.attrib.get("Target", "")
            ext = el.attrib.get("TargetMode", "Internal") == "External"
            r = {"id": rid, "type": el.attrib.get("Type", ""), "target": tgt, "external": ext,
                 "resolved": None if ext else _resolve(base, tgt)}
            if not ext and tgt and r["resolved"] not in names:
                if not (r["resolved"] or "").endswith("/") and tgt.split("#")[0]:
                    probs.append("%s 的内部关系 %s 目标 %s 不存在" % (n, rid, tgt))
            lst.append(r)
        rels_map[src if n != "_rels/.rels" else ""] = lst

    def rels_of(part):
        return rels_map.get(part, [])
    office = [r for r in rels_of("") if r["type"].endswith("/officeDocument") or
              (kind in ("vsdx", "vsdm") and r["type"].endswith("/visio/2010/relationships/document"))]
    if not office:
        probs.append("_rels/.rels 中没有 officeDocument 关系")
        return probs
    main = office[0]["resolved"]
    if main not in names:
        probs.append("officeDocument 目标 %s 不存在" % main)
        return probs
    exp_main = MAIN_PART.get(kind)
    if exp_main and main != exp_main:
        probs.append("主部件为 %s，%s 应为 %s" % (main, kind, exp_main))
    if kind in MAIN_CT and ctype(main) != MAIN_CT[kind]:
        probs.append("主部件内容类型 %r 与 %s 不符（应为 %s）" % (ctype(main), kind, MAIN_CT[kind]))
    macro = kind in ("docm", "xlsm", "pptm", "vsdm")
    vba = [r for r in rels_of(main) if r["type"].endswith("/vbaProject")]
    if macro:
        if not vba:
            probs.append("宏版本 %s 的主部件没有 vbaProject 关系" % kind)
        for r in vba:
            vp = r["resolved"]
            if vp not in names:
                continue
            if ctype(vp) != CT_VBA:
                probs.append("%s 内容类型应为 %s，实际 %r" % (vp, CT_VBA, ctype(vp)))
            try:
                c = X.CFB(parts[vp])
                for pr in c.problems:
                    probs.append("%s：%s" % (vp, pr))
                srcs, vp_probs = X.vba_sources(c)
                probs.extend("%s：%s" % (vp, x) for x in vp_probs)
                if not any(p.endswith("PROJECT") for p in c.streams):
                    probs.append("%s 缺少 PROJECT 流" % vp)
            except X.CFBError as e:
                probs.append("%s 不是有效 CFB：%s" % (vp, e))
    elif any(n.lower().endswith("vbaproject.bin") for n in names):
        probs.append("非宏版本 %s 却包含 vbaProject.bin（Office 打开时会拒绝或丢弃宏）" % kind)
    rel = lambda part, suffix: [r for r in rels_of(part) if r["type"].endswith(suffix)]  # noqa: E731
    if kind in ("docx", "docm"):
        if "word/document.xml" not in names:
            probs.append("docx 缺少 word/document.xml")
    elif kind in ("xlsx", "xlsm"):
        wb = parts.get("xl/workbook.xml")
        if wb is None:
            probs.append("xlsx 缺少 xl/workbook.xml")
        else:
            root, _e = _parse_xml(wb)
            ids = {r["id"]: r for r in rels_of("xl/workbook.xml")}
            nsheets = 0
            if root is not None:
                for el in root.iter():
                    if X._local(el.tag) == "sheet":
                        nsheets += 1
                        rid = None
                        for k, v in el.attrib.items():
                            if k.endswith("}id"):
                                rid = v
                        if rid not in ids:
                            probs.append("工作表 %r 的关系 %s 不存在" % (el.attrib.get("name"), rid))
                        elif ids[rid]["resolved"] not in names:
                            probs.append("工作表 %r 的部件 %s 不存在" % (el.attrib.get("name"), ids[rid]["resolved"]))
            if nsheets == 0:
                probs.append("工作簿没有任何 sheet")
    elif kind in ("pptx", "pptm"):
        pres = "ppt/presentation.xml"
        if pres not in names:
            probs.append("pptx 缺少 ppt/presentation.xml")
        else:
            masters = rel(pres, "/slideMaster")
            if not masters:
                probs.append("presentation 没有 slideMaster 关系")
            layouts = [n for n in names if (ctype(n) or "").endswith("presentationml.slideLayout+xml")]
            if not layouts:
                probs.append("缺少 slideLayout 部件")
            for m in masters:
                if m["resolved"] in names and not rel(m["resolved"], "/slideLayout"):
                    probs.append("slideMaster %s 没有引用任何 slideLayout" % m["resolved"])
                if m["resolved"] in names and not rel(m["resolved"], "/theme"):
                    probs.append("slideMaster %s 没有 theme 关系" % m["resolved"])
            if not rel(pres, "/theme"):
                probs.append("presentation 没有 theme 关系")
            ids = {r["id"]: r for r in rels_of(pres)}
            root, _e = _parse_xml(parts[pres])
            if root is not None:
                for el in root.iter():
                    ln = X._local(el.tag)
                    if ln in ("sldId", "sldMasterId", "notesMasterId", "handoutMasterId"):
                        rid = [v for k, v in el.attrib.items() if k.endswith("}id")]
                        if not rid or rid[0] not in ids:
                            probs.append("presentation.xml 的 %s 引用了不存在的关系 %s" % (ln, rid))
            slides = rel(pres, "/slide")
            for s in slides:
                if s["resolved"] in names and not rel(s["resolved"], "/slideLayout"):
                    probs.append("幻灯片 %s 没有 slideLayout 关系" % s["resolved"])
            notes = [n for n in names if (ctype(n) or "").endswith("presentationml.notesSlide+xml")]
            if notes:
                nm = rel(pres, "/notesMaster")
                if not nm:
                    probs.append("存在备注页但 presentation 没有 notesMaster 关系")
                elif nm[0]["resolved"] not in names:
                    probs.append("notesMaster 部件不存在")
                else:
                    root2, _ = _parse_xml(parts[pres])
                    if root2 is not None and not any(X._local(e.tag) == "notesMasterIdLst" for e in root2.iter()):
                        probs.append("presentation.xml 缺少 notesMasterIdLst")
    return probs


ODF_MIME = {"odt": "application/vnd.oasis.opendocument.text", "ods": "application/vnd.oasis.opendocument.spreadsheet",
            "odp": "application/vnd.oasis.opendocument.presentation", "odg": "application/vnd.oasis.opendocument.graphics"}


def check_odf(data: bytes, ext: str, password: Optional[str] = None) -> List[str]:
    parts, probs, infos = _zip_basic(data, password)
    if parts is None:
        return probs
    if not infos or infos[0].filename != "mimetype":
        probs.append("mimetype 不是 zip 的第一个成员")
    else:
        mi = infos[0]
        if mi.compress_type != zipfile.ZIP_STORED:
            probs.append("mimetype 必须 STORED（不压缩），实际压缩方法 %d" % mi.compress_type)
        off = mi.header_offset
        elen = struct.unpack("<H", data[off + 28:off + 30])[0]
        if elen:
            probs.append("mimetype 本地头带有扩展字段（ODF 要求无扩展字段）")
        if mi.flag_bits & 1:
            probs.append("mimetype 不能加密")
    mt = parts.get("mimetype", b"").decode("ascii", "replace")
    if ext in ODF_MIME and mt != ODF_MIME[ext]:
        probs.append("mimetype 内容 %r 与扩展名 .%s 不符（应为 %s）" % (mt, ext, ODF_MIME[ext]))
    if "META-INF/manifest.xml" not in parts:
        probs.append("缺少 META-INF/manifest.xml")
    else:
        root, err = _parse_xml(parts["META-INF/manifest.xml"])
        if root is None:
            probs.append("META-INF/manifest.xml 不是良好格式：%s" % err)
        else:
            entries = {}
            for el in root.iter():
                if X._local(el.tag) == "file-entry":
                    fp = mt_ = None
                    for k, v in el.attrib.items():
                        if k.endswith("full-path"):
                            fp = v
                        if k.endswith("media-type"):
                            mt_ = v
                    entries[fp] = mt_
            if entries.get("/") != mt:
                probs.append("manifest.xml 根条目 media-type %r 与 mimetype %r 不一致" % (entries.get("/"), mt))
            for fp in entries:
                if fp and fp != "/" and not fp.endswith("/") and fp not in parts:
                    probs.append("manifest.xml 列出的 %s 不存在" % fp)
            for n in parts:
                if n not in ("mimetype", "META-INF/manifest.xml") and n not in entries and not n.endswith("/"):
                    probs.append("成员 %s 未在 META-INF/manifest.xml 中登记" % n)
    if "content.xml" not in parts:
        probs.append("缺少 content.xml")
    for n, d in parts.items():
        if n.endswith(".xml") or n.endswith(".rdf"):
            _r, err = _parse_xml(d)
            if err:
                probs.append("XML 部件 %s 不是良好格式：%s" % (n, err))
    return probs


def check_ofd(data: bytes, password: Optional[str] = None) -> List[str]:
    parts, probs, _ = _zip_basic(data, password)
    if parts is None:
        return probs
    if "OFD.xml" not in parts:
        return probs + ["缺少 OFD.xml"]
    for n, d in parts.items():
        if n.lower().endswith(".xml"):
            _r, err = _parse_xml(d)
            if err:
                probs.append("XML 部件 %s 不是良好格式：%s" % (n, err))
    root, _e = _parse_xml(parts["OFD.xml"])
    if root is not None:
        roots = [el.text.strip() for el in root.iter() if X._local(el.tag) == "DocRoot" and el.text]
        if not roots:
            probs.append("OFD.xml 缺少 DocBody/DocRoot")
        for r in roots:
            rp = r.lstrip("/")
            if rp not in parts:
                probs.append("DocRoot 指向的 %s 不存在" % r)
            else:
                droot, _ = _parse_xml(parts[rp])
                base = rp.rsplit("/", 1)[0] if "/" in rp else ""
                if droot is not None:
                    for el in droot.iter():
                        if X._local(el.tag) == "Page":
                            loc = el.attrib.get("BaseLoc")
                            if loc:
                                pp = loc.lstrip("/") if loc.startswith("/") else _resolve(base, loc)
                                if pp not in parts:
                                    probs.append("页面 BaseLoc %s 不存在" % loc)
    return probs


def check_drawio(data: bytes) -> List[str]:
    root, err = _parse_xml(data)
    if root is None:
        return ["draw.io XML 不是良好格式：%s" % err]
    tag = X._local(root.tag)
    if tag not in ("mxfile", "mxGraphModel"):
        return ["draw.io 根元素应为 mxfile / mxGraphModel，实际 %s" % tag]
    probs = []
    for d in root.iter():
        if X._local(d.tag) == "diagram":
            if len(d) == 0:
                if not (d.text or "").strip():
                    probs.append("diagram %r 为空" % d.attrib.get("name"))
                    continue
                sub = X.drawio_decompress(d.text.strip())
                if sub is None:
                    probs.append("diagram %r 压缩内容无法解码" % d.attrib.get("name"))
                else:
                    r2, e2 = _parse_xml(sub)
                    if r2 is None:
                        probs.append("diagram %r 解压后的 XML 不是良好格式：%s" % (d.attrib.get("name"), e2))
    return probs


def check_cfb(data: bytes, kind: str) -> List[str]:
    try:
        c = X.CFB(data)
    except X.CFBError as e:
        return ["CFB 无法读取：%s" % e]
    probs = list(c.problems)
    leaves = {p.rsplit("/", 1)[-1] for p in c.streams}
    if kind == "xls":
        wb = c.streams.get("Workbook") or c.streams.get("Book")
        if wb is None or wb[:2] != b"\x09\x08":
            probs.append("Workbook 流不以 BOF(0x0809) 开头")
    elif kind == "doc":
        wd = c.streams.get("WordDocument", b"")
        if wd[:2] != b"\xec\xa5":
            probs.append("WordDocument 流 FIB 标识不是 0xA5EC")
        if len(wd) >= 12:
            flags = struct.unpack("<H", wd[10:12])[0]
            tbl = "1Table" if flags & 0x200 else "0Table"
            if tbl not in c.streams:
                probs.append("FIB 指定的表流 %s 不存在" % tbl)
    elif kind == "ppt":
        if "Current User" not in c.streams:
            probs.append("ppt 缺少 Current User 流")
    elif kind == "msg":
        if "__properties_version1.0" not in c.streams:
            probs.append("msg 缺少根 __properties_version1.0")
        if "__nameid_version1.0" not in c.storages:
            probs.append("msg 缺少 __nameid_version1.0 存储")
    elif kind == "ooxml-encrypted":
        info = c.streams.get("EncryptionInfo", b"")
        if len(info) < 8:
            probs.append("EncryptionInfo 过短")
        if len(c.streams.get("EncryptedPackage", b"")) < 8:
            probs.append("EncryptedPackage 过短")
    elif kind == "vba":
        srcs, vp = X.vba_sources(c)
        probs.extend(vp)
    return probs


def check_pdf(data: bytes) -> List[str]:
    probs = []
    if not re.match(rb"%PDF-\d\.\d", data[:8]):
        probs.append("PDF 文件头不是 %PDF-x.y")
    probs.extend(X.pdf_xref_problems(data))
    return probs


def check_evtx(data: bytes) -> List[str]:
    probs = []
    if len(data) < 4096 + 512:
        return ["evtx 过短"]
    hcrc = struct.unpack("<I", data[124:128])[0]
    if zlib.crc32(data[:120]) != hcrc:
        probs.append("evtx 文件头 CRC32 不符")
    if data[4096:4104] != b"ElfChnk\x00":
        probs.append("evtx 第一个 chunk 签名错误")
    return probs


def _json_check(text: str, low: str) -> List[str]:
    try:
        o = json.loads(text)
    except json.JSONDecodeError as e:
        if low.endswith(".jsonl"):
            try:
                for ln in text.splitlines():
                    if ln.strip():
                        json.loads(ln)
                return []
            except json.JSONDecodeError as e2:
                return ["JSONL 某行无法解析：%s" % e2]
        return ["JSON 无法解析：%s" % e]
    if low.endswith(".ipynb"):
        if not isinstance(o, dict) or o.get("nbformat") != 4:
            return ["ipynb 的 nbformat 应为 4"]
        if not isinstance(o.get("cells"), list) or not isinstance(o.get("metadata"), dict):
            return ["ipynb 缺少 cells 列表或 metadata"]
        for i, c in enumerate(o["cells"]):
            if not isinstance(c, dict) or c.get("cell_type") not in ("code", "markdown", "raw") or "source" not in c:
                return ["ipynb 第 %d 个单元格结构不合法" % i]
            if c["cell_type"] == "code" and ("outputs" not in c or "execution_count" not in c):
                return ["ipynb 第 %d 个代码单元缺少 outputs / execution_count" % i]
        if "nbformat_minor" not in o:
            return ["ipynb 缺少 nbformat_minor"]
    if low.endswith(".har"):
        if not isinstance(o, dict) or not isinstance(o.get("log"), dict) or "entries" not in o["log"]:
            return ["HAR 缺少 log.entries"]
    return []


def check_structure(kind: str, data: bytes, name: str, fmt: str = "", password: Optional[str] = None) -> List[Tuple[str, str]]:
    """对一个文件（或嵌套成员）做格式完整性检查，返回 [(类别, 详情)]。"""
    out: List[Tuple[str, str]] = []
    low = name.lower()
    ext = AB.path_ext(name).lstrip(".")

    def add(cat, lst):
        for x in lst:
            out.append((cat, x))
    if kind in ("docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "vsdx", "vsdm", "xlsb", "ooxml"):
        add("ooxml", check_ooxml(data, kind, password))
    elif kind in ("odt", "ods", "odp", "odg", "odf"):
        add("odf", check_odf(data, ext if ext in ODF_MIME else kind, password))
    elif kind == "ofd":
        add("ofd", check_ofd(data, password))
    elif kind in ("zip", "jar", "epub"):
        parts, probs, _ = _zip_basic(data, password)
        add("zip", [p for p in probs if "没有可用的候选口令（各文件 credential 埋设值）" not in p])
    elif kind == "pdf":
        add("pdf", check_pdf(data))
    elif kind in ("cfb", "doc", "xls", "ppt", "msg", "vba", "ooxml-encrypted"):
        add("cfb", check_cfb(data, kind))
    elif kind == "png":
        add("image", _png(data))
    elif kind == "jpeg":
        add("image", _jpeg(data))
    elif kind == "gif":
        add("image", _gif(data))
    elif kind == "bmp":
        add("image", _bmp(data))
    elif kind == "tiff":
        add("image", _tiff(data))
    elif kind == "webp":
        add("image", _webp(data))
    elif kind == "drawio":
        add("drawio", check_drawio(data))
    elif kind == "evtx":
        add("evtx", check_evtx(data))
    elif kind == "7z":
        try:
            X.SevenZip(data, password)
        except X.SevenZipError as e:
            msg = str(e)
            if "CRC" in msg or "签名" in msg or "越界" in msg or "截断" in msg:
                out.append(("7z", "7z 结构错误：%s" % msg))
    elif kind == "bplist":
        import plistlib
        try:
            plistlib.loads(data)
        except Exception as e:  # noqa: BLE001
            out.append(("plist", "二进制 plist 无法读取：%s" % e))
    if kind in X.TEXT_KINDS or kind == "text":
        dt = X.decode_text(data)
        if dt is None:
            out.append(("text", "文本无法按 BOM/UTF-8/UTF-16/GB18030 解码"))
            return out
        text = dt[0]
        jsonish = kind == "json" or low.endswith((".json", ".ipynb", ".har", ".tfstate", ".jsonl")) or \
            fmt in ("json", "ipynb", "har", "tfstate", "postman", "finalshell")
        if jsonish:
            add("json", _json_check(text, low if not fmt == "ipynb" else low + ".ipynb"))
        if kind in ("xml",) or low.endswith((".xml", ".plist", ".ncx", ".svg")):
            _r, err = _parse_xml(data)
            if err:
                out.append(("xml", "XML 不是良好格式：%s" % err))
        if low.endswith(".plist") or fmt.startswith("plist"):
            import plistlib
            try:
                plistlib.loads(data)
            except Exception as e:  # noqa: BLE001
                out.append(("plist", "plistlib 无法读取：%s" % e))
    return out


# ===========================================================================
# manifest 与目录检查
# ===========================================================================

_WIN_RESERVED = {"con", "prn", "aux", "nul"} | {"com%d" % i for i in range(1, 10)} | {"lpt%d" % i for i in range(1, 10)}
_NESTED_CHECK_KINDS = {"docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "vsdx", "vsdm", "odt", "ods", "odp", "ofd",
                       "pdf", "png", "jpeg", "gif", "bmp", "tiff", "webp", "doc", "xls", "ppt", "msg", "drawio"}


def _check_rel_path(rp) -> Optional[str]:
    if not isinstance(rp, str) or not rp.strip():
        return "path 必须是非空字符串"
    if "\\" in rp:
        return "path 不能含反斜杠（统一用 /）"
    if rp.startswith("/") or re.match(r"^[A-Za-z]:", rp) or rp.startswith("//"):
        return "path 不能是绝对路径"
    segs = rp.split("/")
    if any(s in ("", ".", "..") for s in segs):
        return "path 不能含 ..、. 或空段"
    for s in segs:
        if re.search(r'[<>:"|?*\x00-\x1f]', s):
            return "path 段 %r 含 Windows 非法字符" % s
        if s.rstrip(" .") != s:
            return "path 段 %r 以空格或点结尾（Windows 不支持）" % s
        if s.split(".")[0].lower() in _WIN_RESERVED:
            return "path 段 %r 是 Windows 保留名" % s
    return None


def _str_list(v) -> bool:
    return isinstance(v, list) and all(isinstance(x, str) for x in v)


_NAMESPACE_HOSTS = ("schemas.openxmlformats.org", "schemas.microsoft.com", "www.w3.org", "purl.org", "ns.adobe.com",
                    "openoffice.org", "docs.oasis-open.org", "www.ofdspec.org", "www.apple.com", "json-schema.org",
                    "jgraph.github.io", "app.diagrams.net", "schema.getpostman.com", "spec.openapis.org",
                    "www.ietf.org", "tools.ietf.org", "www.opengis.net", "xmlns.com", "www.adobe.com")
_URL_RE = re.compile(r"\b(?:https?|ftp|ldaps?|jdbc:[a-z0-9]+:)//([A-Za-z0-9_.\-\[\]:]+)", re.I)
_EMAIL_RE = re.compile(r"\b[A-Za-z0-9._%+\-]+@([A-Za-z0-9.\-]+\.[A-Za-z]{2,})\b")
_DEEPLINK_RE = re.compile(r"(?<![A-Za-z0-9+.\-])(snssdk\d*|" + "|".join(
    re.escape(x) for x in sorted(REAL_APP_SCHEMES - {"snssdk"}, key=len, reverse=True)) + r")://", re.I)
_IPV4_RE = re.compile(r"(?<![\d.])((?:25[0-5]|2[0-4]\d|1?\d?\d)(?:\.(?:25[0-5]|2[0-4]\d|1?\d?\d)){3})(?![\d.])")


BULK_PII_MIN = 10
_MOBILE_RE = re.compile(r"(?<!\d)1[3-9]\d{9}(?!\d)")
_IDCARD_RE = re.compile(r"(?<![0-9A-Za-z])\d{17}[0-9Xx](?![0-9A-Za-z])")
_CARDNO_RE = re.compile(r"(?<!\d)\d{16,19}(?!\d)")
_MAIL_RE = re.compile(r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}")


def _count_personal_ids(text: str) -> int:
    """文本里不同个人标识的个数：手机号、校验位正确的身份证号、Luhn 正确的银行卡号、邮箱。"""
    from . import ids
    found = set(_MOBILE_RE.findall(text)) | {m.lower() for m in _MAIL_RE.findall(text)}
    ids_ = {m.upper() for m in _IDCARD_RE.findall(text) if ids.id_card_ok(m.upper())}
    found |= ids_
    found |= {m for m in _CARDNO_RE.findall(text) if m not in ids_ and ids.luhn_ok(m)}
    return len(found)


def _is_netmask(a: str) -> bool:
    """点分子网掩码：以 255 开头、二进制为连续的 1 后接连续的 0（如 255.255.252.0、255.255.0.0）。"""
    try:
        n = int.from_bytes(bytes(int(x) for x in a.split(".")), "big")
    except ValueError:
        return False
    return a.startswith("255.") and (n | (n - 1)) & 0xFFFFFFFF == 0xFFFFFFFF


_BODY_PLACEHOLDER = re.compile(r"lorem\s+ipsum|测试测试|示例文本示例文本", re.I)


def _str(v) -> bool:
    return isinstance(v, str) and bool(v.strip())


def _check_planted_extras(rep: "Report", label: str, j: int, p: dict, C: dict) -> None:
    """planted[] 的可选字段：attributes、fictional_grade、normalized、parts 的类型。"""
    if "attributes" in p:
        a = p["attributes"]
        if not isinstance(a, dict):
            rep.add(label, "manifest_field", "planted[%d].attributes 必须是对象（值为字符串、数字或布尔）" % j)
        else:
            for k, v in a.items():
                if not isinstance(k, str) or not k.strip():
                    rep.add(label, "manifest_field", "planted[%d].attributes 的键必须是非空字符串" % j)
                elif v is None or not isinstance(v, (str, int, float, bool)):
                    rep.add(label, "manifest_field", "planted[%d].attributes[%r] 的值必须是字符串、数字或布尔" % (j, k))
    if "fictional_grade" in p:
        g = p["fictional_grade"]
        grades = C.get("fictional_grades", FICTIONAL_GRADES)
        if not isinstance(g, str) or g not in grades:
            rep.add(label, "code", "planted[%d].fictional_grade=%r 不是 %s" % (j, g, " / ".join(grades)))
    if "normalized" in p and not _str(p["normalized"]):
        rep.add(label, "manifest_field", "planted[%d].normalized 必须是非空字符串" % j)
    if "parts" in p:
        v = p["parts"]
        if not (isinstance(v, list) and v and all(_str(x) for x in v)):
            rep.add(label, "manifest_field", "planted[%d].parts 必须是非空字符串数组（复合值的各段原文）" % j)


def _testdata_root(root: Path) -> Path:
    """行业目录 corpus/<行业>/ 的上两级即 testdata/。"""
    return root.resolve().parent.parent


def validate_dir(root, allow_unlisted: bool = False, skip_unavailable: bool = False,
                 allow_incomplete: bool = False, check_generator: bool = True,
                 conv: Optional[dict] = None) -> Report:
    """校验一个行业目录（corpus/<行业>/），返回 Report（不打印、不退出）。

    allow_unlisted    目录中未登记的文件降级为警告
    skip_unavailable  因缺外部工具而无法核验的埋设值降级为警告
    allow_incomplete  覆盖要求（支持矩阵每个格式至少一个文件、主要格式多个文件、gaps）降级为警告
    check_generator   检查 generator 指向的生成脚本是否存在
    """
    from . import ids
    _assert_registry()
    C = conv or CONV
    root = Path(root)
    rep = Report(str(root))
    if not root.is_dir():
        rep.add("", "dir", "行业目录不存在：%s" % root)
        return rep
    mpath = root / C["manifest_name"]
    if not mpath.is_file():
        rep.add("", "manifest", "缺少 %s" % C["manifest_name"])
        return rep
    raw = mpath.read_bytes()
    if raw.startswith(b"\xef\xbb\xbf"):
        rep.add("", "manifest", "manifest 以 UTF-8 BOM 开头（应为无 BOM 的 UTF-8）", "warning")
        raw = raw[3:]
    try:
        man = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as e:
        rep.add("", "manifest", "manifest 不是合法 UTF-8 JSON：%s" % e)
        return rep
    if not isinstance(man, dict):
        rep.add("", "manifest", "manifest 顶层必须是对象")
        return rep
    # ---- 顶层字段
    known_top = set(C["manifest_required"]) | set(C.get("manifest_optional", []))
    for k in C["manifest_required"]:
        if k not in man:
            rep.add("", "manifest_field", "manifest 缺少顶层字段 %s" % k)
    for k in man:
        if k not in known_top:
            rep.add("", "manifest_field", "未知的顶层字段 %s（README 中没有定义）" % k, "warning")
    industries = C["industries"]
    ind = man.get("industry")
    if not _str(ind) or ind not in industries:
        rep.add("", "manifest_field", "industry=%r 不是约定的行业目录名（%s）" % (ind, "、".join(industries)))
        ind = None
    elif ind != root.name:
        rep.add("", "manifest_field", "industry=%r 与目录名 %r 不一致" % (ind, root.name))
    org = man.get("organization")
    if "organization" in man:
        if not isinstance(org, dict):
            rep.add("", "manifest_field", "organization 必须是对象")
        else:
            for k in C["organization_required"]:
                if not _str(org.get(k)):
                    rep.add("", "manifest_field", "organization.%s 缺失或为空" % k)
            if ind:
                want = industries[ind]
                for k in ("full_name", "short_name", "english_name"):
                    if _str(org.get(k)) and org[k] != want[k]:
                        rep.add("", "organization", "organization.%s=%r 与虚构单位表不一致（应为 %r）" % (k, org[k], want[k]))
            if _str(org.get("uscc")) and not ids.uscc_ok(org["uscc"]):
                rep.add("", "organization", "organization.uscc=%r 不是校验位有效的统一社会信用代码" % org["uscc"])
            for k in org:
                if k not in C["organization_required"]:
                    rep.add("", "manifest_field", "organization 中有未知字段 %s" % k, "warning")
    gen = man.get("generator")
    if "generator" in man:
        if not _str(gen):
            rep.add("", "manifest_field", "generator 必须是非空字符串")
        else:
            if ind and gen != C["generator_pattern"].format(industry=ind):
                rep.add("", "manifest_field", "generator=%r 与约定路径 %r 不一致" % (
                    gen, C["generator_pattern"].format(industry=ind)), "warning")
            if check_generator:
                rel = gen[len("testdata/"):] if gen.startswith("testdata/") else gen
                gp = _testdata_root(root) / rel
                if not gp.is_file():
                    rep.add("", "generator", "generator 指向的生成脚本不存在：%s" % gp)
    files = man.get("files")
    if not isinstance(files, list):
        rep.add("", "manifest_field", "files 必须是数组")
        files = []
    if not files:
        rep.add("", "manifest_field", "files 为空")
    gaps = man.get("gaps", [])
    if not isinstance(gaps, list):
        rep.add("", "manifest_field", "gaps 必须是数组")
        gaps = []
    gap_formats = set()
    for j, g in enumerate(gaps):
        if not isinstance(g, dict) or not _str(g.get("format")) or not _str(g.get("reason")):
            rep.add("", "gaps", "gaps[%d] 必须是 {format, reason} 且两者非空" % j)
            continue
        f = g["format"]
        if f not in AB.FORMATS:
            rep.add("", "gaps", "gaps[%d].format=%r 不是支持矩阵中的 format 代码" % (j, f))
            continue
        it = AB.item_of_format(f)
        if it and it.support != AB.UNSUPPORTED:
            rep.add("", "gaps", "gaps[%d]：%s 在支持矩阵中为\"%s\"，不能列入 gaps（应当生成）" % (j, f, it.support))
        gap_formats.add(f)
    fcodes, rcodes, ecodes = set(C["feature_codes"]), set(C["risk_codes"]), set(C["entity_types"])
    file_keys = set(C["file_required"]) | set(C.get("file_optional", []))
    planted_keys = set(C["planted_required"]) | set(C.get("planted_optional", []))
    placeholder = re.compile("|".join(C.get("placeholder_patterns", [])) or r"(?!x)x", re.I)
    seen_paths: Dict[str, int] = {}
    listed = set()
    entries_ok: List[Tuple[int, dict]] = []
    for i, e in enumerate(files):
        tagp = "files[%d]" % i
        if not isinstance(e, dict):
            rep.add(tagp, "manifest_field", "条目必须是对象")
            continue
        rp = e.get("path")
        label = rp if _str(rp) else tagp
        for k in C["file_required"]:
            if k not in e:
                rep.add(label, "manifest_field", "缺少必填字段 %s" % k)
        for k in e:
            if k not in file_keys:
                rep.add(label, "manifest_field", "未知字段 %s（README 中没有定义）" % k, "warning")
        perr = _check_rel_path(rp)
        if perr:
            rep.add(label, "path", perr)
        else:
            key = unicodedata.normalize("NFC", rp).lower()
            if key in seen_paths:
                rep.add(label, "duplicate", "与 files[%d] 路径重复（大小写不敏感比较）" % seen_paths[key])
            seen_paths[key] = i
            listed.add(key)
        fmt = e.get("format")
        feats = e.get("features") if _str_list(e.get("features")) else []
        if "format" in e:
            if not _str(fmt):
                rep.add(label, "manifest_field", "format 必须是非空字符串")
            elif fmt not in AB.FORMATS:
                hint = AB.canonical(fmt)
                rep.add(label, "format", "format=%r 不是支持矩阵中的 format 代码%s" % (
                    fmt, "（应写 %r）" % hint if hint in AB.FORMATS else ""))
            else:
                it = AB.item_of_format(fmt)
                if it and it.support == AB.UNSUPPORTED:
                    rep.add(label, "format", "format=%s 在支持矩阵中为\"不支持\"，validate 无法核验其结构" % fmt, "warning")
        ab = e.get("appendix_b")
        if "appendix_b" in e:
            if ab not in AB.CATEGORIES:
                rep.add(label, "appendix_b", "appendix_b=%r 不是附录 B 的类别名称（须原样书写：%s）" % (ab, "、".join(AB.CATEGORIES)))
            elif _str(fmt) and fmt in AB.FORMATS:
                want = AB.category_of_format(fmt)
                enc_ok = ab == "只识别不解析" and "password_required" in feats and AB.FORMATS[fmt].encryptable
                if ab != want and not enc_ok:
                    rep.add(label, "appendix_b", "appendix_b=%r 与 format=%s 的类别 %r 不一致" % (ab, fmt, want))
        sc = e.get("scenario")
        if "scenario" in e:
            if not _str(sc):
                rep.add(label, "manifest_field", "scenario 必须是非空字符串")
            elif len(sc.strip()) < 6 or placeholder.search(sc):
                rep.add(label, "scenario", "scenario=%r 过短或是占位文字，应写清业务场景" % sc)
        for fld, codes, what in (("features", fcodes, "特征"), ("risks", rcodes, "风险")):
            if fld in e:
                v = e[fld]
                if not _str_list(v):
                    rep.add(label, "manifest_field", "%s 必须是字符串数组" % fld)
                    continue
                for c in v:
                    if c not in codes:
                        rep.add(label, "code", "%s代码 %r 不合法（见 README 代码表）" % (what, c))
                if len(set(v)) != len(v):
                    rep.add(label, "code", "%s 中有重复代码" % fld, "warning")
        # risks 允许为空：没有 GRF-002 风险的文件是评测误报用的反例，不能为凑数贴不相符的风险标签
        pl = e.get("planted")
        if "planted" in e and not isinstance(pl, list):
            rep.add(label, "manifest_field", "planted 必须是数组")
            pl = []
        if isinstance(pl, list):
            if not pl:
                rep.add(label, "planted", "planted 为空（每个文件都要埋设敏感信息）")
            for j, p in enumerate(pl):
                if not isinstance(p, dict):
                    rep.add(label, "manifest_field", "planted[%d] 必须是对象" % j)
                    continue
                for k in C["planted_required"]:
                    if not _str(p.get(k)):
                        rep.add(label, "manifest_field", "planted[%d].%s 缺失或为空" % (j, k))
                for k in p:
                    if k not in planted_keys:
                        rep.add(label, "manifest_field", "planted[%d] 有未知字段 %s" % (j, k), "warning")
                if "type" in p and (not isinstance(p["type"], str) or p["type"] not in ecodes):
                    rep.add(label, "code", "planted[%d].type=%r 不是本体实体类型（%s）" % (j, p["type"], "、".join(C["entity_types"])))
                if "note" in p and not isinstance(p["note"], str):
                    rep.add(label, "manifest_field", "planted[%d].note 必须是字符串" % j)
                _check_planted_extras(rep, label, j, p, C)
        if "ocr_text" in e and not _str_list(e["ocr_text"]):
            rep.add(label, "manifest_field", "ocr_text 必须是字符串数组")
        if not perr:
            entries_ok.append((i, e))
    # ---- 目录扫描：大小、未登记文件
    ignore = set(x.lower() for x in C.get("validate_ignore", []))
    ignore.add(C["manifest_name"].lower())
    total = 0
    for dp, dns, fns in os.walk(root):
        dns.sort()
        for fn in sorted(fns):
            fp = Path(dp) / fn
            rel = fp.relative_to(root).as_posix()
            try:
                sz = fp.stat().st_size
            except OSError:
                continue
            total += sz
            if fp.is_symlink():
                rep.add(rel, "path", "目录中不应有符号链接")
            if rel.lower() in ignore:
                continue
            if unicodedata.normalize("NFC", rel).lower() not in listed:
                rep.add(rel, "unlisted", "文件在目录中但未登记到 manifest", "warning" if allow_unlisted else "error")
    rep.total_bytes = total
    max_dir = int(C["max_dir_bytes"])
    if total > max_dir:
        rep.add("", "size", "目录合计 %d 字节，超过上限 %d（%.1f MB）" % (total, max_dir, max_dir / 1048576))
    # ---- 候选口令：manifest 中全部 credential 埋设值
    cand: List[str] = []
    cand_ctx: Dict[str, str] = {}      # 候选口令 -> 登记它的埋设项的 where / note（“用于打开 <路径>”），用来把口令排到它要打开的文件前面
    cred_where: Dict[str, set] = {}
    all_values: Dict[str, set] = {}
    for _, e in entries_ok:
        for p in e.get("planted") or []:
            if isinstance(p, dict) and _str(p.get("value")):
                all_values.setdefault(p["value"], set()).add(e["path"])
                if p.get("type") == "credential":
                    cred_where.setdefault(p["value"], set()).add(e["path"])
                    cand_ctx[p["value"]] = (cand_ctx.get(p["value"], "") + " " + " ".join(
                        str(p.get(k) or "") for k in ("where", "note"))).strip()
                    if p["value"] not in cand:
                        cand.append(p["value"])
    # ---- 逐文件
    used_pw: Dict[str, str] = {}
    for i, e in entries_ok:
        pw = _check_file(root, e, rep, C, cand, skip_unavailable, cand_ctx)
        if pw is not None:
            used_pw[e["path"]] = pw
    # ---- 口令复用
    for _, e in entries_ok:
        rp = e["path"]
        risks = e.get("risks") if _str_list(e.get("risks")) else []
        if e.get("password_reuse_exempt") and "password_reuse" in risks:
            rep.add(rp, "risk", "password_reuse_exempt 不能与 password_reuse 同时标注", "error")
        mine = [p["value"] for p in e.get("planted") or [] if isinstance(p, dict) and p.get("type") == "credential"
                and _str(p.get("value"))]
        reused = [v for v in mine if (all_values.get(v, set()) - {rp})]
        if "password_reuse" in risks and not reused:
            if rp in used_pw and (all_values.get(used_pw[rp], set()) - {rp}):
                pass   # 加密文件：打开口令另行埋设在其他文件中，视为复用
            else:
                rep.add(rp, "risk", "声明了 password_reuse，但本文件埋设的口令没有作为埋设值出现在其他文件中")
        if reused and "password_reuse" not in risks and not e.get("password_reuse_exempt"):
            rep.add(rp, "risk", "口令 %r 也出现在 %s，但 risks 未声明 password_reuse" % (
                reused[0], "、".join(sorted(all_values[reused[0]] - {rp})[:3])), "warning")
        if e.get("password_reuse_exempt") and not isinstance(e["password_reuse_exempt"], str):
            rep.add(rp, "risk", "password_reuse_exempt 必须写明同一台主机的理由")
    # ---- 覆盖要求
    if ind and files:
        sev = "warning" if allow_incomplete else "error"
        present = {e.get("format") for _, e in entries_ok}
        has_enc = any("password_required" in (e.get("features") or []) for _, e in entries_ok)
        for it in AB.ITEMS:
            if it.support == AB.UNSUPPORTED:
                for f in it.formats:
                    if f not in gap_formats and f not in present:
                        rep.add("", "coverage", "%s（%s）在支持矩阵中为\"不支持\"，必须在 gaps 中说明原因" % (it.label, f), sev)
                continue
            if it.key == "encrypted":
                ok = has_enc
            else:
                ok = bool(present & set(it.formats))
            if not ok:
                rep.add("", "coverage", "附录 B 格式 %s（%s / %s）在支持矩阵中为\"%s\"，本行业还没有生成文件" % (
                    it.label, it.category, "、".join(it.formats), it.support), sev)
        for name, (codes, n) in AB.MAJOR_FORMATS.items():
            cnt = sum(1 for _, e in entries_ok if e.get("format") in codes)
            if cnt < n:
                rep.add("", "coverage", "主要格式\"%s\"只有 %d 个文件，至少需要 %d 个不同场景" % (name, cnt, n), sev)
    rep.coverage_checked = bool(ind and files)
    return rep


def _marker_present(markers, corpus_norm: str, data: bytes) -> bool:
    for m in markers:
        if X.normalize(m) in corpus_norm:
            return True
        for enc in ("utf-8", "utf-16-le", "utf-16-be", "gb18030"):
            try:
                if m.encode(enc) in data:
                    return True
            except UnicodeEncodeError:
                pass
    return False


def _order_candidates(cand: List[str], rp: str, ctx: Optional[Dict[str, str]]) -> List[str]:
    """候选口令的试用顺序：登记它的埋设项在 where / note 里提到该文件（路径或文件名）的排在前面，其余保持原顺序。
    加密的 OpenSSH 私钥每试一个口令要做一次纯 Python 的 bcrypt_pbkdf（16 轮约半分钟），排对顺序才不会白等。"""
    if not ctx:
        return cand
    base = rp.rsplit("/", 1)[-1]
    first = [v for v in cand if rp in ctx.get(v, "") or base in ctx.get(v, "")]
    return first + [v for v in cand if v not in first] if first else cand


def _extract_with_candidates(data: bytes, rp: str, cand: List[str], hook,
                             ctx: Optional[Dict[str, str]] = None) -> Tuple["X.Extraction", Optional[str]]:
    ex = X.extract(data, rp, None, member_hook=hook)
    if not ex.encrypted or (ex.decrypted and not ex.encrypted_parts):
        return ex, None
    for pw in _order_candidates(cand, rp, ctx):
        try:
            ex2 = X.extract(data, rp, pw, member_hook=None)
        except Exception:  # noqa: BLE001
            continue
        if ex2.decrypted and not ex2.encrypted_parts:
            return X.extract(data, rp, pw, member_hook=hook), pw
    return ex, None


# ===========================================================================
# 实体类型检查登记表（默认拒绝）
# ===========================================================================
#
# ENTITY_CHECKS 为 conventions.ALL_ENTITY_TYPES 的每个类型登记一个检查函数
#     fn(s, from_norm) -> (问题 | None, 级别)
# s 是检查依据：manifest 条目带 normalized 就用规范值，否则用 value（文本原样）；from_norm 标明 s 来自规范值。
# 级别（A / B / C / N，见 docs/specs/ontology.md 2.5）由检查器计算，manifest 里声明的 fictional_grade 只做一致性比对：
# A 标准保留值、官方示例值、现场生成的值；B 结构上无法核发的值；C 按真实格式与真实号段生成、可能与真实值重合；N 虚构名称。
# 模块加载与 validate 开始时核对登记表与 ALL_ENTITY_TYPES 完全一致，不一致直接报内部错误；
# 没有登记的类型一律报错（默认拒绝），不会落到"放行"。
#
# 旧的 22 个核心类型：原有检查原样保留（旧语料的结果不变）；原来没有检查的类型登记为显式的「无额外检查」
# （NO_EXTRA_CHECK_TYPES），只有带 normalized 或特定前缀时才做附加检查。id_card、phone、bank_card、uscc
# 的写法（真实区划与号段加随机值，校验位有效）级别记 C；D28 决定不收紧，也不重新生成旧语料。

_Res = Tuple[Optional[str], str]


def _ok(grade: str) -> _Res:
    return None, grade


def _bad(msg: str) -> _Res:
    return msg, ""


@functools.lru_cache(maxsize=None)
def _pinyins() -> frozenset:
    return unit_pinyins(CONV)


@functools.lru_cache(maxsize=None)
def _abbreviations() -> frozenset:
    return unit_abbreviations(CONV)


@functools.lru_cache(maxsize=None)
def _markers() -> tuple:
    return unit_markers(CONV)


def _has_unit_marker(name: str) -> bool:
    low = name.lower()
    return any(m in low for m in _markers())


def _real_name_hit(name: str) -> Optional[str]:
    """名称里的真实名称（黑名单子串）；括号内的说明与平台标签词先剔除。"""
    low = re.sub(r"[（(][^）)]*[）)]", " ", name).lower()
    for w in PLATFORM_LABEL_WORDS:
        low = low.replace(w.lower(), " ")
    for bad in REAL_NAME_BLACKLIST:
        if bad.lower() in low:
            return bad
    return None


def _name_check(s: str, what: str, need_marker: bool = True) -> _Res:
    """名称类（N 级）：不得含真实名称；need_marker 时必须带虚构单位的拼音、简称或登记的品牌词。"""
    hit = _real_name_hit(s)
    if hit:
        return _bad("%s %r 含真实名称 %r（名称类只能用虚构单位的名称，README 第 1 条）" % (what, s, hit))
    if need_marker and not _has_unit_marker(s):
        return _bad("%s %r 不含虚构单位的拼音或简称（名称类须带单位标记，新品牌词登记到 conventions.INDUSTRY_BRAND_WORDS）" % (what, s))
    return _ok("N")


_FREE_URL_HOST_RE = re.compile(r"\b[A-Za-z][A-Za-z0-9+.\-]*://(?:[^/@\s]*@)?(\[[0-9A-Fa-f:.]+\]|[A-Za-z0-9_.\-]+)")


def _free_text_hosts_problem(s: str) -> Optional[str]:
    """自由文本里出现的 URL 主机与 IPv4 必须在保留范围内。"""
    from . import ids
    for m in _FREE_URL_HOST_RE.finditer(s):
        host = m.group(1).strip("[]").lower()
        if host and not (ids.ip_allowed(host) or ids.host_allowed(host)):
            return "出现非保留的主机 %s" % host
    for m in _IPV4_RE.finditer(s):
        a = m.group(1)
        if _is_netmask(a):
            continue
        if not ids.ip_allowed(a) and not a.startswith(("0.", "1.0.", "2.0.", "3.0.")):
            return "出现非保留的 IPv4 %s" % a
    return None


_DOC_SCOPE_RE = re.compile(r"^\?doc:[^#\s]*#")


def _strip_scope(s: str) -> Tuple[bool, str]:
    """去掉作用域前缀 `?doc:<document_id>#`，返回 (是否带前缀, 其余部分)。"""
    m = _DOC_SCOPE_RE.match(s)
    return (True, s[m.end():]) if m else (False, s)


def _split_ns(s: str, prefixes) -> Tuple[Optional[str], str]:
    """`<命名空间>:<标识>` → (命名空间, 标识)；前缀不在表中则 (None, s)。"""
    if ":" in s:
        head, rest = s.split(":", 1)
        if head.lower() in prefixes:
            return head.lower(), rest
    return None, s


# ---------------------------------------------------------------- 网络与 Web 资产

def _chk_ip(s: str, fn: bool) -> _Res:
    from . import ids
    if not ids.ip_allowed(s):
        return _bad("IP %s 不在允许范围（内网 10/8、172.16/12、192.168/16 或文档段 192.0.2.0/24、198.51.100.0/24、"
                    "203.0.113.0/24、2001:db8::/32）" % s)
    return _ok("A")


def _chk_cidr(s: str, fn: bool) -> _Res:
    from . import ids
    if ids.cidr_allowed(s):
        return _ok("A")
    m = re.fullmatch(r"([0-9A-Fa-f:.]+)\s*-\s*([0-9A-Fa-f:.]+)", s)    # 无法对齐的范围：起始IP-结束IP
    if m and ids.ip_allowed(m.group(1)) and ids.ip_allowed(m.group(2)):
        return _ok("A")
    return _bad("网段 %s 不在允许范围" % s)


def _chk_domain(s: str, fn: bool) -> _Res:
    from . import ids
    if not ids.domain_allowed(s):
        return _bad("域名 %s 不是保留域名（*.example、example.com/.net/.org、*.test、*.invalid、*.internal、*.local、"
                    "*.home.arpa）" % s)
    return _ok("A")


_SCHEME_RE = re.compile(r"^([A-Za-z][A-Za-z0-9+.\-]*):")


def _chk_url(s: str, fn: bool) -> _Res:
    from . import ids
    m = _SCHEME_RE.match(s)
    if m and len(m.group(1)) > 1 and not s.startswith("\\\\"):     # 单字母是 Windows 盘符
        sch = m.group(1).lower()
        if sch in REAL_APP_SCHEMES or sch.startswith(REAL_APP_SCHEME_PREFIXES):
            return _bad("URL scheme %s 是真实应用的深链，会在设备上唤起真实应用；自定义深链只能用虚构单位拼音加 app（如 lanchuanapp://、pengyuapp://）"
                        % sch)
        if sch == "jdbc":                  # jdbc:<子协议>://主机:端口/库：urlsplit 看不到嵌套的主机，单独核对
            mm = re.search(r"//(?:[^/@\s]*@)?(\[[0-9A-Fa-f:.]+\]|[^/:?;\s]+)", s)
            if mm and not (ids.ip_allowed(mm.group(1).strip("[]")) or ids.host_allowed(mm.group(1))):
                return _bad("JDBC URL %s 的主机 %s 不是保留域名或允许的地址" % (s, mm.group(1)))
            return _ok("A")
        if sch not in STANDARD_URL_SCHEMES:
            if sch.endswith("app") and sch[:-3] in _pinyins():
                return _ok("N")            # 虚构单位的自定义深链，不指向任何网络主机
            return _bad("URL scheme %s 不是标准协议；自定义应用 scheme 必须是虚构单位拼音加 app（如 lanchuanapp://、pengyuapp://）" % sch)
    if not ids.url_allowed(s):
        return _bad("URL / UNC 路径 %s 的主机不是保留域名或允许的地址" % s)
    return _ok("A")


def _chk_mac(s: str, fn: bool) -> _Res:
    from . import ids
    if not ids.mac_ok(s):
        return _bad("MAC 地址 %s 格式无效" % s)
    h = re.sub(r"[^0-9A-Fa-f]", "", s).lower()
    if h.startswith("00005e0053") or h.startswith("01005e9010"):    # RFC 7042 文档段
        return _ok("A")
    if int(h[:2], 16) & 0x02:                                       # 本地管理位为 1，不会与厂商 OUI 冲突
        return _ok("A")
    return _ok("C")                                                 # 旧写法：全局管理地址，继续接受


_SVC_RE = re.compile(r"^(?P<host>\[[0-9A-Fa-f:.]+\]|[^\s:/\[\]#]+):(?P<port>\d{1,5})(?:/(?P<proto>[A-Za-z]+))?$")


def _chk_service(s: str, fn: bool) -> _Res:
    from . import ids
    _, rest = _strip_scope(s)
    m = _SVC_RE.match(rest)
    if not m:
        return _bad("端口服务 %r 不是「主机:端口[/协议]」形式（IPv6 主机加方括号，协议缺省 tcp）" % s)
    host, port, proto = m.group("host"), int(m.group("port")), (m.group("proto") or "tcp").lower()
    if not 1 <= port <= 65535:
        return _bad("端口服务 %s 的端口 %d 越界" % (s, port))
    if proto not in ("tcp", "udp", "sctp"):
        return _bad("端口服务 %s 的协议 %s 不是 tcp / udp / sctp" % (s, proto))
    ok = ids.ip_allowed(host[1:-1]) if host.startswith("[") else ids.host_allowed(host)
    if not ok:
        return _bad("端口服务 %s 的主机 %s 不是保留域名、文档地址段或私网地址" % (s, host))
    return _ok("A")


_HTTP_METHOD_RE = re.compile(r"^(?:GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS)\s+", re.I)


def _chk_web_path(s: str, fn: bool) -> _Res:
    from . import ids
    _, rest = _strip_scope(s)
    rest = _HTTP_METHOD_RE.sub("", rest)
    path = rest
    if "#" in rest:
        site, path = rest.split("#", 1)
        if not ids.host_allowed(site):
            return _bad("网站目录 %s 的站点 %s 不是保留域名、文档地址段或私网地址" % (s, site))
    if re.match(r"^[A-Za-z][A-Za-z0-9+.\-]*://", path):
        return _bad("网站目录 %s 带主机的完整地址应登记为 url，web_path 只写路径（或「站点#路径」）" % s)
    if not path.startswith("/"):
        return _bad("网站目录 %r 的路径部分必须以 / 开头" % s)
    return _ok("A")


def _chk_asn(s: str, fn: bool) -> _Res:
    m = re.fullmatch(r"(?i)(?:AS\s?)?(\d{1,10})", s)
    if not m:
        return _bad("自治系统号 %r 不是 AS<数字>" % s)
    n = int(m.group(1))
    if n in (0, 23456, 65535) or 65552 <= n <= 131071 or n >= 4294967295:
        return _bad("自治系统号 AS%d 是保留号（0、23456、65535、65552–131071、4294967295 不分配给运营商）" % n)
    if (64496 <= n <= 64511 or 65536 <= n <= 65551 or 64512 <= n <= 65534 or 4200000000 <= n <= 4294967294):
        return _ok("A")                    # RFC 5398 文档号段与 RFC 6996 私有号段
    return _ok("C")                        # 任意合法的公网 ASN


def _chk_wifi(s: str, fn: bool) -> _Res:
    return _name_check(s, "SSID")


def _chk_network_zone(s: str, fn: bool) -> _Res:
    p = _free_text_hosts_problem(s)
    if p:
        return _bad("网络区域 %r %s" % (s, p))
    hit = _real_name_hit(s)
    if hit:
        return _bad("网络区域 %r 含真实名称 %r" % (s, hit))
    return _ok("A")


# ---------------------------------------------------------------- 移动与互联网应用

_APP_PKG_SEG = re.compile(r"[A-Za-z][A-Za-z0-9_\-]*")


def _real_package_hit(parts) -> Optional[str]:
    """包名各段里命中的真实品牌（conventions.REAL_PACKAGE_ORGS：等于该词，或词长 ≥ 6 时包含该词）。"""
    for seg in parts:
        low = seg.lower()
        for b in REAL_PACKAGE_ORGS:
            if low == b or (len(b) >= 6 and b in low):
                return b
    return None


def _app_package(ident: str) -> _Res:
    parts = ident.split(".")
    if len(parts) < 3 or not all(_APP_PKG_SEG.fullmatch(p) for p in parts):
        return _bad("应用包名 %r 不是反向域名形式（至少三段、每段以字母开头，如 com.<单位拼音>.<应用>）" % ident)
    hit = _real_package_hit(parts)
    if hit:
        return _bad("应用包名 %r 含真实品牌 %r（包名按反向域名取值，组织段不得是已知真实品牌；名单见 conventions.REAL_PACKAGE_ORGS）"
                    % (ident, hit))
    low0, low1 = parts[0].lower(), parts[1].lower()
    if low0 == "example":
        return _ok("B")                    # 以保留顶级域 example 起头，反向后是 *.example，不会被注册
    if low0 in ("com", "net", "org") and low1 == "example":
        return _ok("A")                    # example.com / .net / .org 的反向形式（RFC 2606 保留）
    return _ok("C")


def _app_biz(b64: str) -> _Res:
    try:
        raw = base64.b64decode(b64 + "=" * (-len(b64) % 4), validate=True)
    except (ValueError, TypeError):
        return _bad("__biz 值 %r 不是合法 base64" % b64)
    if not raw:
        return _bad("__biz 值 %r 解码为空" % b64)
    return _ok("C" if raw.isdigit() else "B")      # 真实 __biz 解码为纯数字；解码为非数字串的是标记形态


# 数字型的开放平台标识（命名空间 → (格式, 说明))：按真实格式接受，级别 C
_APP_ID_NUMERIC = {
    "wxpay_mch": (r"[1-9]\d{9}", "微信支付商户号 / 服务商号是 10 位数字"),
    "alipay_pid": (r"2088\d{12}", "支付宝 PID 是 2088 开头的 16 位数字"),
    "unionpay_mch": (r"\d{15}", "银联商户号是 15 位数字"),
    "qq": (r"[1-9]\d{7,9}", "QQ 互联 AppID 是 8–10 位数字（常见为 10 开头的 9 位）"),
}
# 第三方 SDK 的应用标识：厂商没有统一格式，只核对字符集与长度
_APP_ID_SDK = ("dingtalk", "douyin", "baidu", "kuaishou", "jd", "meituan", "umeng", "jpush", "getui", "amap",
               "baidumap")


def _chk_app_id(s: str, fn: bool) -> _Res:
    ns, ident = _split_ns(s, NAMESPACE_PREFIXES["app_id"])
    if ns is None:
        if ident.startswith("__biz="):
            ns = "wechat"
        elif re.fullmatch(r"wx[0-9a-f]{16}|gh_[0-9a-f]{12}", ident):
            ns = "wechat"
        elif re.fullmatch(r"ww[0-9a-f]{16}", ident):
            ns = "wecom"
        elif re.fullmatch(r"cli_[0-9a-z]{16}", ident):
            ns = "feishu"
        elif re.fullmatch(r"7E57[A-Z0-9]{6}", ident):
            ns = "apple_team"
        elif re.fullmatch(r"20\d{14}", ident):
            ns = "alipay"
        elif re.fullmatch(r"__UNI__[0-9A-Fa-f]{7}", ident):
            ns = "dcloud"
        elif re.fullmatch(r"[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z0-9_\-]+){2,}", ident):
            ns = "android"
        else:
            return _bad("无法识别的应用标识 %r：请在 normalized 里写 <命名空间>:<标识>（命名空间见 ontology.md 2.6）" % s)
    if ns in ("android", "ios", "harmony", "quickapp"):
        return _app_package(ident)
    if ns == "wechat":
        if ident.startswith(("__biz=", "biz:")):
            return _app_biz(ident.split("=", 1)[1] if "=" in ident else ident[4:])
        if ident in OFFICIAL_EXAMPLE_APP_IDS:
            return _ok("A")                # 官方文档里的示例 AppID
        if re.fullmatch(r"wx[0-9a-f]{16}|gh_[0-9a-f]{12}", ident):
            return _ok("C")
        return _bad("微信系标识 %r 必须是 wx 加 16 位小写十六进制（AppID），或 gh_ 加 12 位小写十六进制（原始 ID），或 __biz=<base64>" % ident)
    if ns == "wecom":
        if re.fullmatch(r"ww[0-9a-f]{16}", ident):
            return _ok("C")
        return _bad("企业微信 CorpID %r 必须是 ww 加 16 位小写十六进制" % ident)
    if ns == "feishu":
        if re.fullmatch(r"cli_[0-9a-z]{16}", ident):
            return _ok("C")
        return _bad("飞书应用 ID %r 必须是 cli_ 加 16 位小写字母数字" % ident)
    if ns == "apple_team":
        if re.fullmatch(r"[A-Z0-9]{10}", ident):
            return _ok("C")
        return _bad("Apple Team ID %r 必须是 10 位大写字母数字" % ident)
    if ns == "alipay":
        if re.fullmatch(r"2099\d{12}", ident):
            return _ok("B")                # 2099 开头：真实号以 2014–2026 年份开头，2099 结构上不可能
        if re.fullmatch(r"20(?:1[4-9]|2[0-6])\d{12}", ident):
            return _ok("C")
        return _bad("支付宝 AppID %r 必须是 16 位数字，以 2014–2026 年份开头" % ident)
    if ns == "dcloud":
        if re.fullmatch(r"__UNI__[0-9A-Fa-f]{7}", ident):
            return _ok("C")
        return _bad("DCloud 应用标识 %r 必须是 __UNI__ 加 7 位十六进制" % ident)
    if ns in _APP_ID_NUMERIC:
        rx, why = _APP_ID_NUMERIC[ns]
        if re.fullmatch(rx, ident):
            return _ok("C")
        return _bad("%s 标识 %r 格式无效：%s" % (ns, ident, why))
    if ns in _APP_ID_SDK:
        if re.fullmatch(r"[A-Za-z0-9_\-]{8,64}", ident):
            return _ok("C")
        return _bad("%s 标识 %r 须是 8–64 位字母数字" % (ns, ident))
    return _bad("应用标识命名空间 %r 没有登记格式" % ns)


def _chk_mobile_app(s: str, fn: bool) -> _Res:
    return _name_check(s, "APP 名称")


def _chk_mini_program(s: str, fn: bool) -> _Res:
    return _name_check(s, "小程序名称")


def _chk_official_account(s: str, fn: bool) -> _Res:
    return _name_check(s, "公众号名称")


def _handle_res(ident: str, what: str) -> _Res:
    """句柄类（社交账号、Telegram 群等）：不得含真实名称；带虚构单位标记记 N，其余按真实格式记 C。"""
    hit = _real_name_hit(ident)
    if hit:
        return _bad("%s %r 含真实名称 %r" % (what, ident, hit))
    return _ok("N" if _has_unit_marker(ident) else "C")


def _chk_chat_group(s: str, fn: bool) -> _Res:
    plat, ident = _split_ns(s, NAMESPACE_PREFIXES["chat_group"])
    if plat is None:
        if re.fullmatch(r"\d{5,12}", s):
            plat, ident = "qq", s
        elif re.fullmatch(r"oc_[0-9a-f]{32}", s):
            plat, ident = "feishu", s
        elif re.fullmatch(r"\d+@chatroom", s):
            plat, ident = "wechat", s
        elif _has_unit_marker(s):                 # 群名（N 级）：带虚构单位标记的业务词
            return _name_check(s, "群名")
        else:
            return _bad("无法识别的群聊 %r：写 <平台>:<群 ID>（normalized），或带虚构单位标记的群名" % s)
    if plat == "qq":
        if re.fullmatch(r"[1-9]\d{4,9}", ident):
            return _ok("C")
        if re.fullmatch(r"[1-9]\d{10,11}", ident):
            return _ok("B")                       # 现有群号最多 10 位，11–12 位结构上未分配
        return _bad("QQ 群号 %r 必须是 5–10 位数字（11–12 位是未分配的标记形态）" % ident)
    if plat == "wechat":
        m = re.fullmatch(r"(\d{6,12})@chatroom", ident)
        if m:
            return _ok("B" if m.group(1).startswith("000") else "C")
        return _bad("微信群 %r 必须是数字房间号加 @chatroom" % ident)
    if plat == "feishu":
        if re.fullmatch(r"oc_[0-9a-f]{32}", ident):
            return _ok("A")
        return _bad("飞书群 %r 必须是 oc_ 加 32 位小写十六进制" % ident)
    if plat in ("dingtalk", "wecom"):
        if re.fullmatch(r"[A-Za-z0-9+/_\-=@]{8,64}", ident):
            return _ok("C")
        return _bad("%s 群 ID %r 须是 8–64 位的字母数字（钉钉 chatid 形如 cid…==）" % (plat, ident))
    if re.fullmatch(r"-?\d{6,14}", ident):
        return _ok("C")                           # Telegram 数字 ID
    if re.fullmatch(r"@?[A-Za-z][A-Za-z0-9_]{4,31}", ident):
        return _handle_res(ident, "Telegram 群")
    return _bad("Telegram 群 %r 必须是 @用户名（5–32 位字母数字下划线）或数字 ID" % ident)


# ---------------------------------------------------------------- 主机、设备与场所

def _chk_host(s: str, fn: bool) -> _Res:
    from . import ids
    v = s
    if ids.host_allowed(v):
        return _ok("N")
    if "." in v and not re.fullmatch(r"[\d.]+", v) and not ids.domain_allowed(v):
        return _bad("主机名 %s 带域名后缀但不是保留域名" % v)
    if re.fullmatch(r"[\d.]+", v) and not ids.ip_allowed(v):
        return _bad("主机 %s 是不允许的 IP" % v)
    return _ok("N")


_DEVICE_SERIAL_KINDS = ("serial", "service_tag", "smbios_uuid", "asset_tag", "terminal_id", "gb28181_id", "device_id")
_UUID_RE = re.compile(r"[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}")


def _chk_device_serial(s: str, fn: bool) -> _Res:
    from . import ids
    kind, ident = _split_ns(s, _DEVICE_SERIAL_KINDS)
    if kind is None:
        if re.fullmatch(r"\d{20}", s):
            kind = "gb28181_id"
        elif _UUID_RE.fullmatch(s):
            kind = "smbios_uuid"
        elif "-ZC-" in s.upper():
            kind = "asset_tag"
        elif "TEST" in s.upper():
            kind = "serial"
        else:
            return _bad("无法识别的设备序列号 %r：写 <kind>:<值>（kind：%s）" % (s, "、".join(_DEVICE_SERIAL_KINDS)))
    if kind in ("serial", "service_tag", "device_id"):
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9\-_/.]{4,31}", ident):
            return _bad("%s %r 必须是 5–32 位的字母数字（可含 - _ / .）" % (kind, ident))
        return _ok("B" if "TEST" in ident.upper() else "C")      # 固定段 TEST 是标记形态
    if kind == "smbios_uuid":
        if _UUID_RE.fullmatch(ident) and not set(ident.replace("-", "")) <= {"0"}:
            return _ok("A")
        return _bad("SMBIOS UUID %r 不是有效的非全零 UUID" % ident)
    if kind == "asset_tag":
        if re.fullmatch(r"[A-Za-z0-9]{2,8}-ZC-\d{4}-\d{3,6}", ident):
            return _ok("N")
        return _bad("资产编号 %r 必须是 <虚构单位缩写>-ZC-<年份>-<序号>" % ident)
    if kind == "terminal_id":
        if re.fullmatch(r"[A-Za-z0-9_\-]{4,32}", ident):
            return _ok("N")
        return _bad("终端编号 %r 格式无效" % ident)
    if not re.fullmatch(r"\d{20}", ident):
        return _bad("GB 28181 设备编码 %r 必须是 20 位数字" % ident)
    if ident.startswith("000000"):
        return _ok("B")                    # 区划段 000000 未分配
    if ids.region_ok(ident[:6]):
        return _ok("C")
    return _bad("GB 28181 设备编码 %r 前 6 位不是有效的行政区划码" % ident)


def _chk_remote_access_id(s: str, fn: bool) -> _Res:
    tool, ident = _split_ns(s, NAMESPACE_PREFIXES["remote_access_id"])
    if tool is None and ":" in s:
        return _bad("远程控制标识 %r 的工具前缀不在命名空间前缀表中" % s)
    digits = re.sub(r"[\s\-]", "", ident)
    if re.fullmatch(r"\d{8,11}", digits):
        return _ok("B" if digits.startswith("000") else "C")      # 000 开头是标记形态
    return _bad("远程控制标识 %r 必须是 8–11 位数字（可按三位一组加空格）" % ident)


_MDI_KINDS = ("imei", "imsi", "iccid", "meid", "idfa", "idfv", "gaid", "oaid", "android_id", "udid")


def _chk_mobile_device_id(s: str, fn: bool) -> _Res:
    from . import ids
    kind, ident = _split_ns(s, _MDI_KINDS)
    if kind is None:
        if re.fullmatch(r"\d{15}", s):
            r = _chk_mobile_device_id("imei:" + s, fn)
            return r if r[0] is None else _chk_mobile_device_id("imsi:" + s, fn)
        if re.fullmatch(r"89\d{17,18}", s):
            kind, ident = "iccid", s
        else:
            return _bad("无法识别的移动终端标识 %r：写 <kind>:<值>（kind：%s）" % (s, "、".join(_MDI_KINDS)))
    if kind == "imei":
        if not (re.fullmatch(r"\d{15}", ident) and ids.luhn_ok(ident)):
            return _bad("IMEI %r 必须是 Luhn 有效的 15 位数字" % ident)
        return _ok("B" if ident[:2] == "00" else "C")             # TAC 00 开头：GSMA 为测试设备预留
    if kind == "imsi":
        if not re.fullmatch(r"\d{15}", ident):
            return _bad("IMSI %r 必须是 15 位数字" % ident)
        mcc = ident[:3]
        if mcc == "001":
            return _ok("B")                                       # ITU-T E.212 测试网络
        if re.fullmatch(r"[2-7]\d{2}", mcc):
            return _ok("C")
        return _bad("IMSI %r 的 MCC %s 不是 E.212 分配的国家码（2xx–7xx，如中国 460）" % (ident, mcc))
    if kind == "iccid":
        if not (re.fullmatch(r"89\d{17,18}", ident) and ids.luhn_digit(ident[:-1]) == ident[-1]):
            return _bad("ICCID %r 必须是 89 开头、Luhn 有效的 19–20 位数字" % ident)
        return _ok("B" if ident.startswith("89999") else "C")     # 89999：不存在的国家码段
    if kind == "meid":
        if not re.fullmatch(r"[0-9A-Fa-f]{14,15}", ident):
            return _bad("MEID %r 必须是 14 位十六进制（可带第 15 位校验位）" % ident)
        if len(ident) == 15 and ids.meid_check_digit(ident[:14]) != ident[14].upper():
            return _bad("MEID %r 的第 15 位校验位不符（十六进制 Luhn，应为 %s）" % (ident, ids.meid_check_digit(ident[:14])))
        rr = int(ident[:2], 16)
        if rr == 0:
            return _ok("B")                                       # 首字节 00 不在已分配的区段（推断，待核对）
        if rr >= 0xA0:
            return _ok("C")
        return _bad("MEID %r 的首字节 %s 不在 A0–FF（MEID 的区域编码范围）" % (ident, ident[:2]))
    if kind in ("idfa", "idfv", "gaid", "oaid"):
        if re.fullmatch(r"[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-4[0-9A-Fa-f]{3}-[89abAB][0-9A-Fa-f]{3}-[0-9A-Fa-f]{12}", ident) \
                or (kind == "oaid" and re.fullmatch(r"[0-9a-f]{32}", ident)):
            return _ok("A")
        return _bad("%s %r 必须是随机 UUID v4（oaid 也可为 32 位十六进制），禁止全零" % (kind, ident))
    if kind == "android_id":
        if re.fullmatch(r"[0-9a-f]{16}", ident):
            return _ok("C")
        return _bad("Android ID %r 必须是 16 位小写十六进制" % ident)
    if re.fullmatch(r"[0-9a-fA-F]{40}", ident) or re.fullmatch(r"[0-9A-Fa-f]{8}-[0-9A-Fa-f]{16}", ident):
        return _ok("A")
    return _bad("UDID %r 必须是 40 位十六进制或 8-16 位新式 UDID" % ident)


def _chk_facility(s: str, fn: bool) -> _Res:
    p = _free_text_hosts_problem(s)
    if p:
        return _bad("场所 %r %s" % (s, p))
    return _name_check(s, "场所名称", need_marker=False)


# ---------------------------------------------------------------- 系统与软件

_OSS_PRODUCTS = frozenset({
    "nginx", "apache", "httpd", "tomcat", "jetty", "mysql", "mariadb", "postgresql", "postgres", "redis",
    "mongodb", "elasticsearch", "kibana", "logstash", "kafka", "rabbitmq", "zookeeper", "openssh", "openssl",
    "openvpn", "wireguard", "strongswan", "linux", "ubuntu", "debian", "centos", "alpine", "docker",
    "kubernetes", "jenkins", "gitlab", "nexus", "grafana", "prometheus", "nacos", "spring", "log4j", "struts",
    "shiro", "fastjson", "wildfly", "jboss", "php", "python", "nodejs", "openjdk", "samba", "bind", "dnsmasq",
    "haproxy", "squid", "vsftpd", "proftpd", "openldap", "phpmyadmin", "wordpress", "drupal", "minio", "pkg",
})


def _chk_product(s: str, fn: bool) -> _Res:
    if s.startswith("pkg:"):
        if re.fullmatch(r"pkg:[a-z0-9.+\-]+/\S+", s):
            return _ok("A")
        return _bad("依赖库 %r 不是 purl（pkg:<类型>/<名称>[@<版本>]）" % s)
    hit = _real_name_hit(s)
    if hit:
        return _bad("产品 %r 含真实厂商名称 %r（商业应用、安全设备与国产化厂商用虚构品牌镜像）" % (s, hit))
    first = re.split(r"[@\s/]", s.strip().lower(), 1)[0]
    return _ok("A" if first in _OSS_PRODUCTS else "N")


def _chk_database(s: str, fn: bool) -> _Res:
    return _name_check(s, "数据库名", need_marker=False)


_FILE_SHARE_SCHEMES = ("smb", "cifs", "nfs", "afp", "ftp", "ftps", "sftp", "dav", "davs", "webdav", "file")


def _chk_file_share(s: str, fn: bool) -> _Res:
    from . import ids
    if s.startswith("\\\\"):
        host = s[2:].split("\\", 1)[0]
        if not ids.host_allowed(host):
            return _bad("文件共享 %s 的主机 %s 不是保留域名或允许的地址" % (s, host))
        return _ok("A")
    m = re.match(r"^([A-Za-z][A-Za-z0-9+.\-]*)://([^/\s]*)", s)
    if m:
        if m.group(1).lower() not in _FILE_SHARE_SCHEMES:
            return _bad("文件共享 %s 的协议 %s 不是 smb / nfs 等共享协议" % (s, m.group(1)))
        host = m.group(2).rsplit("@", 1)[-1]
        if host and not ids.host_allowed(host):
            return _bad("文件共享 %s 的主机 %s 不是保留域名或允许的地址" % (s, host))
    return _ok("A")


def _chk_file_path(s: str, fn: bool) -> _Res:
    from . import ids
    _, rest = _strip_scope(s)
    if rest.startswith("\\\\"):
        host = rest[2:].split("\\", 1)[0]
        return _ok("A") if ids.host_allowed(host) else _bad("文件路径 %s 的 UNC 主机 %s 不是保留域名或允许的地址" % (s, host))
    m = re.match(r"^(?P<h>\[[0-9A-Fa-f:.]+\]|[A-Za-z0-9_.\-]+):(?P<p>[/\\].*)$", rest)
    if m and len(m.group("h")) > 1:                  # 单字母是 Windows 盘符
        h = m.group("h")
        ok = ids.ip_allowed(h[1:-1]) if h.startswith("[") else ids.host_allowed(h)
        if not ok:
            return _bad("文件路径 %s 的主机 %s 不是保留域名、文档地址段或私网地址" % (s, h))
    return _ok("A")


def _chk_code_repo(s: str, fn: bool) -> _Res:
    from . import ids
    host = ""
    if "://" in s:
        try:
            host = urlsplit(s).hostname or ""
        except ValueError:
            host = ""
    else:
        m = re.match(r"^[\w.\-]+@([^:/\s]+):", s)           # scp 风格 git@host:org/repo.git
        host = m.group(1) if m else s.split("/")[0].split(":")[0]
    if not host or not ids.host_allowed(host):
        return _bad("代码仓库 %s 的主机 %r 不是保留域名或允许的地址（主机一律用 git.<单位域名>.example）" % (s, host))
    return _ok("A")


_REGISTRY_TAG = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_.\-]{0,127}")


def _chk_container_image(s: str, fn: bool) -> _Res:
    from . import ids
    v = s
    digest = None
    if "@sha256:" in v:
        v, digest = v.split("@sha256:", 1)
        if not re.fullmatch(r"[0-9a-f]{64}", digest):
            return _bad("镜像摘要 %r 不是 64 位十六进制" % digest)
    parts = v.split("/")
    last = parts[-1]
    if ":" in last:
        last, tag = last.rsplit(":", 1)
        if not _REGISTRY_TAG.fullmatch(tag):
            return _bad("镜像标签 %r 无效" % tag)
        parts[-1] = last
    if len(parts) > 1 and ("." in parts[0] or ":" in parts[0] or parts[0] == "localhost"):
        reg = parts[0]
        if reg == "docker.io" and len(parts) > 1 and parts[1] == "library":
            return _ok("A")
        if not ids.host_allowed(reg):
            return _bad("镜像 %s 的仓库地址 %s 不是保留域名或允许的地址（registry.<单位域名>.example）" % (s, reg))
        return _ok("A")
    if len(parts) == 1 or parts[0] == "library":
        return _ok("A")                              # 官方公共镜像（nginx、redis）
    return _bad("镜像 %s 没有仓库地址，且命名空间 %r 可能对应真实的公共镜像账号" % (s, parts[0]))


_HASH_LEN = {"md5": 32, "sha1": 40, "sha256": 64, "sha512": 128, "sm3": 64}
_KNOWN_FILE_HASHES = frozenset({
    "d41d8cd98f00b204e9800998ecf8427e", "da39a3ee5e6b4b0d3255bfef95601890afd80709",
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e",
    "44d88612fea8a8f36de82e1278abb02f", "3395856ce81f2b7382dee72602f798b642f14140",
    "275a021bbfb6489e54d471899f7db9d1663fc695ec2fe2a2c4538aabf651fd0f",
})


def _chk_file_hash(s: str, fn: bool) -> _Res:
    m = re.fullmatch(r"(?:(md5|sha1|sha256|sha512|sm3):)?([0-9A-Fa-f]{32,128})", s)
    if not m:
        return _bad("文件哈希 %r 不是 <算法>:<十六进制>" % s)
    algo, hx = m.group(1), m.group(2).lower()
    if algo is None:
        algo = {32: "md5", 40: "sha1", 64: "sha256", 128: "sha512"}.get(len(hx))
        if algo is None:
            return _bad("文件哈希 %r 的长度 %d 无法对应算法" % (s, len(hx)))
    elif len(hx) != _HASH_LEN[algo]:
        return _bad("%s 哈希应为 %d 位十六进制，实际 %d 位" % (algo, _HASH_LEN[algo], len(hx)))
    if hx in _KNOWN_FILE_HASHES:
        return _ok("A")                    # 空文件、EICAR 测试文件等公开的标准值
    if len(set(hx)) <= 2:
        return _bad("文件哈希 %s 是明显的占位值（只含一两种字符）" % s)
    return _ok("A")                        # 随机哈希（空间 ≥ 2^128），视为现场生成


def _chk_data_asset(s: str, fn: bool) -> _Res:
    return _name_check(s, "数据资产名称", need_marker=False)


# ---------------------------------------------------------------- 云与基础设施

_AWS_DOC_ACCOUNTS = ("123456789012", "111122223333", "444455556666")
_AZURE_DOC_RE = re.compile(r"00000000-0000-4000-8000-[0-9a-f]{12}")


def _chk_cloud_account(s: str, fn: bool) -> _Res:
    prov, rest = _split_ns(s, NAMESPACE_PREFIXES["cloud_account"])
    ident = rest.rsplit(":", 1)[-1] if prov else s
    if prov is None:
        if re.fullmatch(r"\d{12}", ident):
            prov = "aws"
        elif _UUID_RE.fullmatch(ident):
            prov = "azure"
        elif re.fullmatch(r"\d{16}", ident):
            prov = "aliyun"
        elif re.fullmatch(r"\d{13}", ident):
            prov = "tencent"
        else:
            return _bad("无法识别的云账号 %r：写 <provider>:<scope_kind>:<id>（normalized）" % s)
    if prov == "aws":
        if ident in _AWS_DOC_ACCOUNTS:
            return _ok("A")                # 官方文档示例号
        if re.fullmatch(r"\d{12}", ident):
            return _ok("C")
        return _bad("AWS 账号 %r 必须是 12 位数字" % ident)
    if prov == "azure":
        if _AZURE_DOC_RE.fullmatch(ident) or _UUID_RE.fullmatch(ident):
            return _ok("A")                # 文档形态，或随机 GUID（空间 2^122，视为现场生成）
        return _bad("Azure 标识 %r 必须是 GUID" % ident)
    if prov == "aliyun":
        if re.fullmatch(r"9999\d{12}", ident):
            return _ok("B")                # 9999 开头：真实 UID 以 1 开头（待核对）
        if re.fullmatch(r"\d{16}", ident):
            return _ok("C")
        return _bad("阿里云 UID %r 必须是 16 位数字" % ident)
    if prov == "tencent":
        if re.fullmatch(r"\d{13}", ident):
            return _ok("B")                # 现有 UIN 为 9–12 位，13 位结构上未分配（待核对）
        if re.fullmatch(r"\d{9,12}", ident):
            return _ok("C")
        return _bad("腾讯云 UIN %r 必须是 9–12 位数字" % ident)
    if re.fullmatch(r"[A-Za-z0-9_\-]{6,64}", ident):
        return _ok("C")
    return _bad("%s 账号标识 %r 须是 6–64 位的字母数字（可含 _ -）" % (prov, ident))


_CLOUD_ID_RE = re.compile(r"[a-z][a-z0-9]{0,9}-[0-9a-z]{8,40}")


def _chk_cloud_resource(s: str, fn: bool) -> _Res:
    m = re.match(r"^arn:(aws(?:-cn|-us-gov)?):([^:]*):([^:]*):([^:]*):(.+)$", s)
    if m:
        acct = m.group(4)
        if acct and not re.fullmatch(r"\d{12}", acct):
            return _bad("ARN %s 的账号 %r 必须是 12 位数字或为空" % (s, acct))
        return _ok("A" if (not acct or acct in _AWS_DOC_ACCOUNTS) else "C")
    prov, rest = _split_ns(s, NAMESPACE_PREFIXES["cloud_resource"])
    ident = rest.rsplit(":", 1)[-1] if prov else s
    if prov in (None, "aws") and re.fullmatch(r"[a-z]+-[0-9a-f]{8,17}", ident):
        return _ok("A")                    # AWS 资源 ID：前缀加 8 或 17 位十六进制
    if _CLOUD_ID_RE.fullmatch(ident):
        return _ok("C")                    # 阿里云、腾讯云等的 <类型前缀>-<随机串>
    if _UUID_RE.fullmatch(ident):
        return _ok("A")
    low = ident.lower()
    if prov in (None, "aws") and (low.startswith("fictional-") or any(p in low for p in _pinyins())):
        return _ok("N")                    # 按名称命名的资源（桶、函数、角色）：带 fictional- 前缀或虚构单位拼音
    return _bad("云资源标识 %r：须是 ARN、<类型前缀>-<8–40 位字母数字> 的资源 ID、UUID，或带 fictional- / 虚构单位拼音的名称" % s)


_BUCKET_SCHEMES = {"s3": "aws-s3", "oss": "aliyun-oss", "cos": "tencent-cos", "obs": "huawei-obs",
                   "tos": "volc-tos", "gs": "gcp"}


def _bucket_name(b: str) -> _Res:
    low = b.lower()
    if low.startswith("fictional-"):
        return _ok("A")
    if any(p in low for p in _pinyins()):
        return _ok("N")
    return _bad("桶名 %r 必须带 fictional- 前缀或虚构单位拼音（对象存储桶名全局唯一，通用名可能已被真实用户注册）" % b)


def _chk_object_bucket(s: str, fn: bool) -> _Res:
    from . import ids
    m = re.match(r"^(s3|oss|cos|obs|tos|gs)://([^/\s]+)", s)
    if m:
        return _bucket_name(m.group(2))
    prov, rest = _split_ns(s, NAMESPACE_PREFIXES["object_bucket"])
    if prov == "minio":
        host = rest.split("/", 1)[0]
        return _ok("A") if ids.host_allowed(host) else _bad("MinIO 地址 %s 的主机不是保留域名或允许的地址" % s)
    name = rest.split("/", 1)[0]
    if "." in name and re.search(r"[A-Za-z]\.[A-Za-z]", name):      # 端点主机形式：只允许保留域名（厂商后缀加 .example）
        if not ids.domain_allowed(name):
            return _bad("桶端点 %s 是真实云厂商域名下的可注册桶；只用 URI / ARN 形式或厂商后缀加 .example 的变体" % name)
    return _bucket_name(name)


def _chk_k8s_cluster(s: str, fn: bool) -> _Res:
    p = _free_text_hosts_problem(s)
    return _bad("Kubernetes 集群 %r %s" % (s, p)) if p else _name_check(s, "集群名", need_marker=False)


# ---------------------------------------------------------------- 身份与权限

def _scope_problem(sid: str) -> Optional[str]:
    """account / user_group 的系统标识（「@」之后）：只能指向保留域名、文档与私网地址、example.* 包名。"""
    from . import ids
    _, sid = _strip_scope(sid.strip())
    if not sid:
        return "系统标识为空"
    low = sid.lower()
    if low.startswith(("ad:", "cloud:")):
        return None
    if low.startswith("app:"):
        return _chk_app_id(sid[4:].lstrip(":"), True)[0]
    if low.startswith("repo:"):
        host = sid[5:].split("/")[0].split(":")[0]
        return None if ids.host_allowed(host) else "代码仓库主机 %s 不是保留域名或允许的地址" % host
    m = _SVC_RE.match(sid)
    host = m.group("host") if m else sid
    ok = ids.ip_allowed(host[1:-1]) if host.startswith("[") else ids.host_allowed(host)
    return None if ok else "系统主机 %s 不是保留域名、文档地址段或私网地址" % host


def _chk_account(s: str, fn: bool) -> _Res:
    if fn and "@" in s:
        p = _scope_problem(s.rsplit("@", 1)[1])
        if p:
            return _bad("账号 %s：%s" % (s, p))
    return _ok("A")


def _chk_user_group(s: str, fn: bool) -> _Res:
    if fn and "@" in s:
        p = _scope_problem(s.rsplit("@", 1)[1])
        if p:
            return _bad("用户组 %s：%s" % (s, p))
    return _ok("A")


def _chk_ad_domain(s: str, fn: bool) -> _Res:
    from . import ids
    if re.search(r"(?i)\bDC=", s):
        names = [".".join(re.findall(r"(?i)DC=([^,\s（()）]+)", s))]
    else:
        names = re.findall(r"[A-Za-z0-9_\-]+(?:\.[A-Za-z0-9_\-]+)+", s)
    for n in names:
        if not ids.domain_allowed(n):
            return _bad("目录域 %s 的 DNS 名 %s 不是保留域名（用 corp.<简称>.example 或 .test）" % (s, n))
    return _ok("A" if names else "N")


# ---------------------------------------------------------------- 凭据与密钥

def _no_extra(grade: str):
    """显式登记为「无额外检查」的类型：旧语料没有对它做过检查，保持不变。"""
    def _chk(s: str, fn: bool) -> _Res:
        return _ok(grade)
    _chk.no_extra = True                 # type: ignore[attr-defined]
    return _chk


def _chk_private_key(s: str, fn: bool) -> _Res:
    if fn and s.startswith("SHA256:") and not re.fullmatch(r"SHA256:[A-Za-z0-9+/]{43}", s):
        return _bad("私钥规范值 %r 不是 SHA256:<43 字符 base64>" % s)
    if fn and s.startswith(("spki:", "blob:")) and not re.fullmatch(r"(?:spki|blob):[0-9a-f]{16,}", s):
        return _bad("私钥规范值 %r 不是 spki:/blob:<十六进制>" % s)
    return _ok("A")


_SSH_KEY_RE = re.compile(r"(?:^|\s)(ssh-rsa|ssh-ed25519|ssh-dss|ecdsa-sha2-nistp(?:256|384|521)|"
                         r"sk-ssh-ed25519@openssh\.com|sk-ecdsa-sha2-nistp256@openssh\.com)\s+([A-Za-z0-9+/=]+)(?:\s+(\S.*))?$")


def _chk_public_key(s: str, fn: bool) -> _Res:
    from . import ids
    if re.fullmatch(r"SHA256:[A-Za-z0-9+/]{43}", s):
        return _ok("A")
    if re.fullmatch(r"(?i)md5:(?:[0-9a-f]{2}:){15}[0-9a-f]{2}|md5:[0-9a-f]{32}|(?:[0-9a-f]{2}:){15}[0-9a-f]{2}", s):
        return _ok("A")
    if re.fullmatch(r"spki:[0-9a-f]{16,}", s):
        return _ok("A")
    if s.startswith("-----BEGIN PUBLIC KEY-----") or s.startswith("-----BEGIN RSA PUBLIC KEY-----"):
        return _ok("A")
    m = _SSH_KEY_RE.search(s)
    if m:
        try:
            raw = base64.b64decode(m.group(2), validate=True)
            tlen = struct.unpack(">I", raw[:4])[0]
            ktype = raw[4:4 + tlen].decode("ascii")
        except (ValueError, struct.error, UnicodeDecodeError):
            return _bad("公钥行的 base64 部分无法解码为 SSH 线路格式")
        if ktype != m.group(1):
            return _bad("公钥行声明 %s，实际密钥类型 %s" % (m.group(1), ktype))
        comment = (m.group(3) or "").strip()
        for tok in comment.split():
            if "@" in tok and not ids.host_allowed(tok.rsplit("@", 1)[1]):      # user@host：主机是保留域名或内网短主机名
                return _bad("公钥 comment 里的 %s 的主机不是保留域名或内网主机名（comment 用 test@保留域名）" % tok)
        return _ok("A")
    return _bad("公钥 %r 不是指纹（SHA256: / md5:）、公钥行或 PEM 公钥" % s[:40])


def _chk_access_key(s: str, fn: bool) -> _Res:
    from . import ids
    ok, why = ids.access_key_ok(s)
    return _ok("A") if ok else _bad(why)


def _chk_certificate(s: str, fn: bool) -> _Res:
    if fn:
        m = re.match(r"^(sha256|sha1|md5):(.*)$", s)
        if m and not re.fullmatch(r"[0-9a-f]{%d}" % {"sha256": 64, "sha1": 40, "md5": 32}[m.group(1)], m.group(2)):
            return _bad("证书规范值 %r 的摘要不是 %s 对应长度的小写十六进制" % (s, m.group(1)))
    return _ok("A")


_WEBHOOK_TOKEN_RE = re.compile(r"[A-Za-z0-9_\-]{16,}")


def _chk_webhook(s: str, fn: bool) -> _Res:
    if not re.match(r"^https?://", s, re.I):
        return _bad("Webhook %r 必须是 http(s) 地址" % s[:40])
    p, _g = _chk_url(s, fn)
    if p:
        return _bad(p)
    try:
        sp = urlsplit(s)
    except ValueError:
        return _bad("Webhook 地址无法解析")
    cands = [sp.path.rsplit("/", 1)[-1]] + [v for _k, v in parse_qsl(sp.query)]
    if not any(_WEBHOOK_TOKEN_RE.fullmatch(c) for c in cands):
        return _bad("Webhook 地址 %s 里没有找到令牌（128 位 UUID 或 256 位随机十六进制）" % s[:60])
    return _ok("A")


# ---------------------------------------------------------------- 组织与人员

def _chk_organization(s: str, fn: bool) -> _Res:
    # 旧语料里有 110 个虚构厂商名不含单位标记，这里只做真实名称检查，不强制单位标记
    return _name_check(s, "组织名称", need_marker=False)


def _chk_uscc(s: str, fn: bool) -> _Res:
    from . import ids
    if not ids.uscc_ok(s):
        return _bad("统一社会信用代码 %s 校验位无效" % s)
    return _ok("B" if s[2:4] == "00" else "C")           # 区划段 00 开头：GB/T 2260 无对应；其余是旧写法


# ---------------------------------------------------------------- 个人身份信息

_PHONE_RESERVED = (re.compile(r"^(?:\+?1[-. ]?)?(?:\(?\d{3}\)?[-. ]?)?555[-. ]?01\d\d$"),        # 北美 555-0100 至 0199
                   re.compile(r"^(?:\+44[-. ]?|0)7700[-. ]?900\d{3}$"))                     # 英国 Ofcom 07700 900000–900999


def _chk_phone(s: str, fn: bool) -> _Res:
    from . import ids
    if any(r.match(s) for r in _PHONE_RESERVED):
        return _ok("A")
    if not ids.phone_ok(s):
        return _bad("电话号码 %s 不是有效号段（手机 1[3-9] 开头 11 位、固话 区号-号码）" % s)
    return _ok("C")                                      # 大陆号码没有保留段：旧写法继续接受


def _chk_email(s: str, fn: bool) -> _Res:
    from . import ids
    if not ids.email_allowed(s):
        return _bad("邮箱 %s 的域名不是保留域名" % s)
    return _ok("A")


def _chk_id_card(s: str, fn: bool) -> _Res:
    from . import ids
    if not ids.id_card_ok(s):
        return _bad("身份证号 %s 的区划码 / 出生日期 / 校验位无效" % s)
    return _ok("B" if s[:2] == "99" else "C")             # 区划段 99 在 GB/T 2260 中无对应；其余是旧写法


_ID_DOC_KINDS = ("passport", "hkm_permit", "tw_permit", "service_card", "police_card")
_ID_DOC_NUMBER = {"passport": r"[A-Za-z0-9]{6,9}", "hkm_permit": r"[CHMchm]\d{8,10}", "tw_permit": r"\d{8}",
                  "service_card": r"\d{6,12}", "police_card": r"\d{5,8}", "": r"[A-Za-z0-9]{6,12}"}


def _chk_id_document(s: str, fn: bool) -> _Res:
    parts = s.split(":")
    kind = parts[0].lower() if len(parts) > 1 else ""
    if kind and kind not in _ID_DOC_KINDS:
        return _bad("证件类型 %r 不在 %s 之内" % (parts[0], "、".join(_ID_DOC_KINDS)))
    num = parts[-1].strip()
    if kind == "passport" and len(parts) >= 3:
        issuer = parts[1].strip().upper()
        if not re.fullmatch(r"[A-Z]{3}", issuer):
            return _bad("护照发行国 %r 必须是 3 位字母代码（ICAO 9303，如 CHN、UTO）" % parts[1])
        if issuer == "UTO":                # ICAO 9303 保留的虚构国家，护照样例用
            if re.fullmatch(r"[A-Z0-9]{6,9}", num.upper()):
                return _ok("A")
            return _bad("UTO 护照号 %r 必须是 6–9 位字母数字" % num)
    if not re.fullmatch(_ID_DOC_NUMBER[kind], num):
        return _bad("%s 号码 %r 格式无效（应为 %s）" % (kind or "证件", num, _ID_DOC_NUMBER[kind]))
    digits = re.sub(r"\D", "", num)
    marked = bool(digits) and (set(digits) == {"0"} or digits.startswith("0000"))     # 全零或 0000 前导：标记形态
    return _ok("B" if marked else "C")


def _chk_social_account(s: str, fn: bool) -> _Res:
    from . import ids
    plat, ident = _split_ns(s, NAMESPACE_PREFIXES["social_account"])
    if plat is None:
        plat = "qq" if re.fullmatch(r"\d{5,11}", s) else "wechat" if s.startswith("wxid_") else "*"
    if plat == "qq":
        if not re.fullmatch(r"[1-9]\d{4,10}", ident):
            return _bad("QQ 号 %r 必须是 5–11 位数字（QQ 号是 32 位无符号整数，最大 4294967295）" % ident)
        return _ok("B" if int(ident) > 4294967295 else "C")    # 超过 2^32 的 11 位数字历史上不会分配（标记形态）
    if plat in ("wechat", "*") and re.fullmatch(r"wxid_[0-9A-Za-z_\-]{6,24}", ident):
        return _ok("C")
    if plat == "wechat" and re.fullmatch(r"\d{11}", ident) and ids.mobile_ok(ident):
        return _ok("C")                               # 微信号恰好是手机号：按手机号规则（C）
    if re.fullmatch(r"\d{5,20}", ident) and plat != "*":
        return _ok("C")                               # 微博、B 站、抖音等平台的数字 UID
    if re.fullmatch(r"@?[A-Za-z0-9_.\-\u4e00-\u9fff]{3,40}", ident):
        return _handle_res(ident, "社交账号")
    return _bad("社交账号 %r 格式无效：QQ 取 5–11 位数字，微信取 wxid_ 加字母数字或自定义微信号，其余平台取 3–40 位的句柄或数字 UID" % s)


_MEMBER_KINDS = ("employee", "student", "patient", "customer", "police_no", "social_security", "housing_fund",
                 "policy", "claim", "ticket", "pnr", "order", "waybill")


def _chk_member_no(s: str, fn: bool) -> _Res:
    kind, sep, num = s.partition("#")
    if not sep:
        kind, num = "", s
    elif kind not in _MEMBER_KINDS:
        return _bad("机构内编号的 kind %r 不在 %s 之内" % (kind, "、".join(_MEMBER_KINDS)))
    num = num.strip()
    if not num:
        return _bad("机构内编号 %r 的号码为空" % s)
    m = _IDCARD_RE.search(num)
    if m:                                             # 内含身份证号：走 id_card 的规则
        return _chk_id_card(m.group(0).upper(), fn)
    if kind in ("social_security", "housing_fund", "police_no"):
        if not re.fullmatch(r"[0-9A-Za-z]{6,20}", num):
            return _bad("%s 编号 %r 必须是 6–20 位字母数字" % (kind, num))
        return _ok("B" if num.startswith("000") else "C")     # 000 开头是标记形态
    return _ok("A")


_PLATE_PROVS = "京津沪渝冀豫云辽黑湘皖鲁新苏浙赣鄂桂甘晋蒙陕吉闽贵粤青藏川宁琼"
# 燃油 7 位；新能源 8 位：小型车 D / F 在序号前，大型车 D / F 在序号后；序号不用 I、O；不收警、使、军等特殊号牌
_PLATE_RE = re.compile(r"^[%s][A-HJ-NP-Z](?:[DF][A-HJ-NP-Z0-9]{5}|[A-HJ-NP-Z0-9]{5}[DF]|[A-HJ-NP-Z0-9]{5})$" % _PLATE_PROVS)
_VIN_TRANS = dict(zip("ABCDEFGHJKLMNPRSTUVWXYZ", [1, 2, 3, 4, 5, 6, 7, 8, 1, 2, 3, 4, 5, 7, 9, 2, 3, 4, 5, 6, 7, 8, 9]))
_VIN_WEIGHTS = (8, 7, 6, 5, 4, 3, 2, 10, 0, 9, 8, 7, 6, 5, 4, 3, 2)
_VIN_YEAR_CODES = "ABCDEFGHJKLMNPRSTVWXY123456789"           # 第 10 位年份码：不含 I、O、Q、U、Z、0


def _vin_check_ok(vin: str) -> bool:
    total = sum((int(c) if c.isdigit() else _VIN_TRANS[c]) * w for c, w in zip(vin, _VIN_WEIGHTS))
    r = total % 11
    return vin[8] == ("X" if r == 10 else str(r))


def _chk_vehicle_id(s: str, fn: bool) -> _Res:
    kind, ident = _split_ns(s, ("plate", "vin"))
    if kind is None:
        kind = "vin" if re.fullmatch(r"[A-Z0-9]{17}", s) else "plate"
    if kind == "plate":
        if not _PLATE_RE.fullmatch(ident):
            return _bad("车牌 %r 格式无效（省份简称 + 字母 + 5 位序号；新能源 8 位带 D / F；序号不用 I、O，不收警、使、军等特殊号牌）" % ident)
        core = ident[3:] if len(ident) == 8 and ident[2] in "DF" else ident[2:7]
        return _ok("B" if set(core) == {"0"} else "C")      # 序号全零（不在选号池内）是标记形态
    if not re.fullmatch(r"[A-HJ-NPR-Z0-9]{17}", ident):
        return _bad("车架号 %r 必须是 17 位且不含 I、O、Q" % ident)
    if ident[9] not in _VIN_YEAR_CODES:
        return _bad("车架号 %r 的第 10 位 %s 不是有效的年份码" % (ident, ident[9]))
    if not _vin_check_ok(ident):
        return _bad("车架号 %r 第 9 位校验码不符合 ISO 3779 / GB 16735 的算法" % ident)
    return _ok("B" if ident[0] == "0" else "C")             # WMI 首字符 0（地区区段不含 0）是标记形态


_REAL_PLACES = ("北京", "上海", "天津", "重庆", "广州", "深圳", "杭州", "南京", "武汉", "成都", "西安", "郑州", "长沙",
                "济南", "青岛", "苏州", "合肥", "福州", "厦门", "昆明", "沈阳", "哈尔滨", "长春", "大连", "宁波", "无锡",
                "佛山", "东莞", "河北", "山西", "辽宁", "吉林", "黑龙江", "江苏", "浙江", "安徽", "福建", "江西", "山东",
                "河南", "湖北", "湖南", "广东", "海南", "四川", "贵州", "云南", "陕西", "甘肃", "青海", "台湾", "内蒙古",
                "广西", "西藏", "宁夏", "新疆", "香港", "澳门")


def _chk_address(s: str, fn: bool) -> _Res:
    for p in _REAL_PLACES:
        if p in s:
            return _bad("地址 %r 含真实地名 %r（行政区划取虚构的临澜市等，道路用虚构路名）" % (s, p))
    for m in re.finditer(r"(?:路|街|道|巷|弄|大道)(\d+)(?:-\d+)?号", s):
        if int(m.group(1)) < 9000:
            return _bad("地址 %r 的门牌号 %s 小于 9000（虚构地址取 9000 以上的大号）" % (s, m.group(1)))
    return _ok("N")


# ---------------------------------------------------------------- 金融

_PUBLIC_TEST_CARDS = frozenset({
    "4111111111111111", "4012888888881881", "4242424242424242", "4000056655665556", "5555555555554444",
    "5105105105105100", "2223003122003222", "378282246310005", "371449635398431", "6011111111111117",
    "6011000990139424", "3530111333300000", "3566002020360505", "30569309025904", "38520000023237",
    "6200000000000005",
})


def _chk_bank_card(s: str, fn: bool) -> _Res:
    from . import ids
    if not ids.luhn_ok(s):
        return _bad("银行卡号 %s 不满足 Luhn 校验" % s)
    d = re.sub(r"[ -]", "", s)
    if d in _PUBLIC_TEST_CARDS:
        return _ok("A")                                # 卡组织公开测试卡号
    return _ok("B" if d.startswith("0") else "C")       # MII 0 无支付卡使用；其余是旧写法


def _iban_ok(iban: str) -> bool:
    t = iban[4:] + iban[:4]
    return int("".join(str(int(c, 36)) for c in t)) % 97 == 1


_KNOWN_CRYPTO_ADDRS = frozenset({
    "0xd8da6bf26964af9d7eed9e03e53415d37aa96045", "0xde0b295669a9fd93d5f28d9ec85e40f4cb697bae",
    "0x0000000000000000000000000000000000000000", "0x000000000000000000000000000000000000dead",
    "1a1zp1ep5qgefi2dmptftl5slmv7divfna", "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq",
})


_IBAN_LENGTHS = {
    "AD": 24, "AE": 23, "AL": 28, "AT": 20, "AZ": 28, "BA": 20, "BE": 16, "BG": 22, "BH": 22, "BR": 29, "BY": 28,
    "CH": 21, "CR": 22, "CY": 28, "CZ": 24, "DE": 22, "DK": 18, "DO": 28, "EE": 20, "EG": 29, "ES": 24, "FI": 18,
    "FO": 18, "FR": 27, "GB": 22, "GE": 22, "GI": 23, "GL": 18, "GR": 27, "GT": 28, "HR": 21, "HU": 28, "IE": 22,
    "IL": 23, "IQ": 23, "IS": 26, "IT": 27, "JO": 30, "KW": 30, "KZ": 20, "LB": 28, "LC": 32, "LI": 21, "LT": 20,
    "LU": 20, "LV": 21, "MC": 27, "MD": 24, "ME": 22, "MK": 19, "MR": 27, "MT": 31, "MU": 30, "NL": 18, "NO": 15,
    "PK": 24, "PL": 28, "PS": 29, "PT": 25, "QA": 29, "RO": 24, "RS": 22, "SA": 24, "SE": 24, "SI": 19, "SK": 24,
    "SM": 27, "TN": 24, "TR": 26, "UA": 29, "VA": 22, "VG": 24, "XK": 20,
}
# IBAN 注册机构公布的各国示例号（官方示例值）
_IBAN_EXAMPLES = frozenset({"DE89370400440532013000", "GB82WEST12345698765432", "FR1420041010050500013M02606",
                            "ES9121000418450200051332", "IT60X0542811101000000123456", "NL91ABNA0417164300"})


def _chk_financial_account(s: str, fn: bool) -> _Res:
    from . import ids
    kind, sep, ident = s.partition(":")
    if not sep and re.fullmatch(r"0x[0-9a-fA-F]{40}", s):
        kind, ident = "crypto", "evm:" + s
    elif not sep and re.fullmatch(r"[A-Za-z]{2}\d{2}[A-Za-z0-9]{10,30}", s):
        kind, ident = "iban", s
    elif not sep and re.fullmatch(r"\d{19,22}", s):
        kind, ident = "bank", s
    kind = kind.lower()
    if kind == "iban":
        iban = ident.replace(" ", "").upper()
        if not re.fullmatch(r"[A-Z]{2}\d{2}[A-Z0-9]{10,30}", iban) or not _iban_ok(iban):
            return _bad("IBAN %r 的格式或 mod-97 校验不通过" % ident)
        cc = iban[:2]
        if cc == "XX":
            return _ok("A")                # ISO 3166-1 用户自定义码，不会分配给任何国家
        if cc not in _IBAN_LENGTHS:
            return _bad("IBAN %r 的国家码 %s 不在已知的 IBAN 国家表里" % (ident, cc))
        if len(iban) != _IBAN_LENGTHS[cc]:
            return _bad("IBAN %r 的长度 %d 与 %s 的规定长度 %d 不符" % (ident, len(iban), cc, _IBAN_LENGTHS[cc]))
        return _ok("A" if iban in _IBAN_EXAMPLES else "C")
    if kind == "bank":
        if not re.fullmatch(r"\d{10,25}", ident):
            return _bad("银行账号 %r 必须是 10–25 位数字" % ident)
        return _ok("B" if ident.startswith("99") and not ids.luhn_ok(ident) else "C")    # 99 开头且 Luhn 不通过：标记形态
    if kind == "sec_holder":
        m = re.fullmatch(r"(?:[A-Za-z]+:)?([A-Za-z]\d{9}|\d{10})", ident)
        if not m:
            return _bad("股东账户 %r 必须是沪市 A + 9 位数字或深市 10 位数字（可带交易所前缀）" % ident)
        body = m.group(1)[1:] if m.group(1)[0].isalpha() else m.group(1)
        return _ok("B" if set(body) == {"0"} else "C")          # 全零是标记形态
    if kind == "sec_fund":
        if _has_unit_marker(ident):
            return _ok("N")
        return _bad("证券资金账号 %r 须挂靠虚构券商（带单位拼音或简称）" % ident)
    if kind == "crypto":
        chain, _sep, addr = ident.partition(":")
        if addr.lower() in _KNOWN_CRYPTO_ADDRS:
            return _bad("钱包地址 %s 是公开文档里的示例地址（真实可用）" % addr)
        if chain == "evm" and re.fullmatch(r"0x[0-9a-fA-F]{40}", addr):
            return _ok("A")
        if chain in ("btc", "tron", "sol") and re.fullmatch(r"[A-Za-z0-9]{25,62}", addr):
            return _ok("A")
        return _bad("钱包地址 %r 对链 %r 格式无效" % (addr, chain))
    return _bad("金融账户 kind %r 不在 bank、iban、sec_holder、sec_fund、crypto:<链> 之内" % kind)


# ---------------------------------------------------------------- 漏洞、事件与合规

_VULN_PATTERNS = (                                           # (正则, 体系, 最早年份)
    (re.compile(r"^CVE-(\d{4})-\d{4,}$", re.I), "CVE", 1999),
    (re.compile(r"^CNVD-(\d{4})-\d{3,}$", re.I), "CNVD", 2008),
    (re.compile(r"^CNNVD-(\d{4})(\d{2})-\d{3,}$", re.I), "CNNVD", 1999),
)
# 其他公开的厂商与发行版公告号（公共事实，可以用真实值）
_ADVISORY_PATTERNS = (re.compile(r"^MS\d{2}-\d{3}$", re.I), re.compile(r"^RH[SBE]A-\d{4}:\d{4,5}(?:-\d{1,2})?$", re.I),
                      re.compile(r"^USN-\d{3,5}(?:-\d{1,2})?$", re.I), re.compile(r"^DSA-\d{4}(?:-\d{1,2})?$", re.I),
                      re.compile(r"^GHSA(?:-[2-9cfghjmpqrvwx]{4}){3}$", re.I))
_REAL_ADVISORY_PREFIXES = ("MS", "RHSA", "USN", "DSA", "CISCO", "VMSA", "ALAS", "GHSA", "JVN", "ZDI", "KB")
_LAST_ID_YEAR = 2026                                         # 编号年份的合理上限


def _chk_vulnerability(s: str, fn: bool) -> _Res:
    for rx, name, first in _VULN_PATTERNS:
        m = rx.match(s)
        if m:
            year = int(m.group(1))
            if name == "CNNVD" and not 1 <= int(m.group(2)) <= 12:
                return _bad("CNNVD 编号 %s 的月份 %s 无效" % (s, m.group(2)))
            if year == 2099:
                return _ok("B")            # 任何编号机构都不会分配 2099 年：标记形态
            if first <= year <= _LAST_ID_YEAR:
                return _ok("C")
            return _bad("%s 编号 %s 的年份 %d 不在 %d–%d 之内" % (name, s, year, first, _LAST_ID_YEAR))
    if any(rx.match(s) for rx in _ADVISORY_PATTERNS):
        return _ok("C")
    m = re.fullmatch(r"([A-Z]{2,6})-SA-(\d{4})-(\d{3,})", s, re.I)
    if m and m.group(1).upper() not in _REAL_ADVISORY_PREFIXES:
        return _ok("B")                                # 虚构厂商前缀（ZH-SA-2026-001）
    return _bad("漏洞编号 %r 不是 CVE / CNVD / CNNVD 编号（也不是 MS、RHSA、USN、DSA、GHSA 一类公开公告号或虚构厂商公告号）" % s)


_VUL_ID_RE = re.compile(r"(\S+?)-VUL-(\d{4})-(\d+)")


def _chk_reported_issue(s: str, fn: bool) -> _Res:
    for m in re.finditer(r"CVE-(\d{4})-\d{4,}", s, re.I):
        y = int(m.group(1))
        if not (1999 <= y <= _LAST_ID_YEAR or y == 2099):
            return _bad("已报告问题 %r 引用了年份不合理的 CVE %s" % (s[:40], m.group(0)))
    graded = "N"
    for m in _VUL_ID_RE.finditer(s):
        year = int(m.group(2))
        if not (_has_unit_marker(m.group(1)) or m.group(1).lower() in _abbreviations()):
            return _bad("问题编号 %s 必须写作 <虚构单位简称>-VUL-<年份>-<序号>（前缀是虚构单位）" % m.group(0))
        if not (2000 <= year <= _LAST_ID_YEAR or year == 2099):
            return _bad("问题编号 %s 的年份 %d 不合理" % (m.group(0), year))
        if year == 2099:
            graded = "B"                                # 2099 是标记年份
    hit = _real_name_hit(s)
    if hit:
        return _bad("已报告问题 %r 含真实名称 %r" % (s[:40], hit))
    return _ok(graded)


_REAL_THREAT_NAMES = ("apt28", "apt29", "apt1", "lazarus", "fancy bear", "cozy bear", "equation group", "oceanlotus",
                      "sandworm", "turla", "kimsuky", "winnti", "darkhotel", "carbanak", "fin7", "muddywater",
                      "海莲花", "白象", "蔓灵花", "摩罗桫", "毒云藤", "双尾蝎")


def _chk_threat_entity(s: str, fn: bool) -> _Res:
    kind, sep, name = s.partition(":")
    if not sep or " " in kind:
        kind, name = "", s
    low = name.lower()
    for r in _REAL_THREAT_NAMES:
        if r in low:
            return _bad("威胁对象 %r 是真实的威胁组织代号（威胁组织一律虚构，如 APT-TEST-0001）" % name)
    if kind == "threat_actor" or re.search(r"(?i)\bAPT[- ]?\w+", name):
        if re.fullmatch(r"(?i)APT-TEST-\d{4}", name) or _has_unit_marker(name):
            return _ok("N")
        return _bad("威胁组织 %r 必须用虚构代号 APT-TEST-<4 位序号>" % name)
    return _ok("N")


_FILING_SYSTEMS = NAMESPACE_PREFIXES["filing_number"]
_PROV_CHARS = "".join(PROVINCE_CODES)


def _chk_filing_number(s: str, fn: bool) -> _Res:
    from . import ids
    system, v = _split_ns(s, _FILING_SYSTEMS)
    if system is None:
        if "ICP" in v.upper():
            system = "icp"
        elif "公网安备" in v:
            system = "psb"
        elif re.search(r"\d{4}SR\d+", v):
            system = "softcopyright"
        elif re.match(r"[AB]\d-", v):
            system = "telecom_license"
        else:
            return _bad("无法识别的备案编号 %r：写 <体系>:<编号>（体系：%s）" % (s, "、".join(_FILING_SYSTEMS)))
    if system == "icp":
        m = re.search(r"([%s])ICP([备证])\s*(\d+)" % _PROV_CHARS, v, re.I)
        if not m:
            return _bad("ICP 备案号 %r 须写作 <省份简称>ICP备<数字>号（如 沪ICP备2020012345号-1）" % v)
        kind, d = m.group(2), m.group(3)
        if kind == "证":
            return _ok("C") if re.fullmatch(r"\d{6,8}", d) else _bad("ICP 许可证号 %r 的数字段必须是 6–8 位" % v)
        if (len(d) == 10 and d.startswith("2099")) or (len(d) == 8 and d.startswith("00")):
            return _ok("B")                # 2099 年份或 00 前导：备案始于 2005 年，结构上不可能
        if (len(d) == 10 and 2005 <= int(d[:4]) <= _LAST_ID_YEAR) or (len(d) == 8 and 5 <= int(d[:2]) <= _LAST_ID_YEAR - 2000):
            return _ok("C")
        return _bad("ICP 备案号 %r 的数字段须是 8 位（2 位年份 + 6 位序号）或 10 位（4 位年份 + 6 位序号），年份 2005 起" % v)
    if system == "psb":
        m = re.search(r"(?:([%s])\s*)?公网安备\s*(\d{12,14})" % _PROV_CHARS, v)
        if not m:
            return _bad("公安联网备案号 %r 须写作 <省份简称>公网安备<14 位数字>号" % v)
        prov, d = m.group(1), m.group(2)
        if d.startswith("000000"):
            return _ok("B")                # 区划码 000000：GB/T 2260 无此码
        if len(d) != 14 or not ids.region_ok(d[:6]):
            return _bad("公安联网备案号 %r 须是 14 位数字，前 6 位是有效的行政区划码" % v)
        if not prov or PROVINCE_CODES[prov] != d[:2]:
            return _bad("公安联网备案号 %r 的省份简称与区划码 %s 不一致" % (v, d[:6]))
        return _ok("C")
    if system == "telecom_license":
        m = re.search(r"[AB]\d-\s*(\d+)", v)
        d = m.group(1) if m else ""
        if d.startswith("000"):
            return _ok("B")
        if re.fullmatch(r"20(?:0\d|1\d|2[0-6])\d{4}", d):
            return _ok("C")
        return _bad("电信业务经营许可证 %r 的数字段须是 4 位年份（2000–2026）加 4 位序号" % v)
    if system == "softcopyright":
        m = re.search(r"(\d{4})SR(\d{4,8})", v)
        if m:
            year, seq = int(m.group(1)), m.group(2)
            if year == 2099:
                return _ok("B")
            if 2000 <= year <= _LAST_ID_YEAR and len(seq) in (6, 7):
                return _ok("C")
        return _bad("软件著作权登记号 %r 须写作 <2000–2026 年份>SR<6–7 位序号>" % v)
    if system == "mlps":
        m = re.search(r"(?<!\d)(\d{11})-(\d{5})(?!\d)", v)
        if not m:
            return _bad("等保备案证明编号 %r 须写作 11 位数字-5 位数字" % v)
        return _ok("B" if m.group(1).startswith("0000") else "C")
    if system == "org_code":
        m = re.fullmatch(r"\s*([0-9A-Z]{8})-?([0-9X])\s*", v)
        if m and ids._org_check(m.group(1)) == m.group(2):          # noqa: SLF001
            return _ok("C")
        return _bad("组织机构代码 %r 须是 8 位字母数字加校验位（GB 11714）" % v)
    if re.search(r"2099|(?<!\d)0{4,}", v):
        return _ok("B")                    # 2099 年份或 0000 前导：标记形态
    if system == "biz_reg_no":
        return _ok("C") if re.fullmatch(r"\s*\d{15}\s*", v) else _bad("工商注册号 %r 须是 15 位数字" % v)
    if len(re.sub(r"\D", "", v)) >= 6:
        return _ok("C")
    return _bad("备案编号 %r（%s）须含至少 6 位数字" % (v, system))


# ---------------------------------------------------------------- 登记表

ENTITY_CHECKS: Dict[str, Callable[[str, bool], _Res]] = {
    # 网络与 Web 资产
    "ip": _chk_ip, "cidr": _chk_cidr, "domain": _chk_domain, "url": _chk_url, "mac": _chk_mac,
    "service": _chk_service, "web_path": _chk_web_path, "asn": _chk_asn, "wifi": _chk_wifi,
    "network_zone": _chk_network_zone,
    # 移动与互联网应用
    "mobile_app": _chk_mobile_app, "mini_program": _chk_mini_program, "official_account": _chk_official_account,
    "app_id": _chk_app_id, "chat_group": _chk_chat_group,
    # 主机、设备与场所
    "host": _chk_host, "device_serial": _chk_device_serial, "remote_access_id": _chk_remote_access_id,
    "mobile_device_id": _chk_mobile_device_id, "facility": _chk_facility,
    # 系统与软件
    "business_system": _no_extra("N"), "product": _chk_product, "database": _chk_database,
    "file_share": _chk_file_share, "file_path": _chk_file_path, "code_repo": _chk_code_repo,
    "container_image": _chk_container_image, "file_hash": _chk_file_hash, "data_asset": _chk_data_asset,
    # 云与基础设施
    "cloud_account": _chk_cloud_account, "cloud_resource": _chk_cloud_resource, "object_bucket": _chk_object_bucket,
    "k8s_cluster": _chk_k8s_cluster,
    # 身份与权限
    "account": _chk_account, "user_group": _chk_user_group, "ad_domain": _chk_ad_domain,
    # 凭据与密钥
    "credential": _no_extra("A"), "private_key": _chk_private_key, "public_key": _chk_public_key,
    "access_key": _chk_access_key, "connection_string": _no_extra("A"), "password_hash": _no_extra("A"),
    "certificate": _chk_certificate, "webhook": _chk_webhook,
    # 组织与人员
    "person": _no_extra("N"), "organization": _chk_organization, "department": _no_extra("A"), "uscc": _chk_uscc,
    # 个人身份信息
    "phone": _chk_phone, "email": _chk_email, "id_card": _chk_id_card, "id_document": _chk_id_document,
    "social_account": _chk_social_account, "member_no": _chk_member_no, "vehicle_id": _chk_vehicle_id,
    "address": _chk_address,
    # 金融
    "bank_card": _chk_bank_card, "financial_account": _chk_financial_account,
    # 漏洞、事件与合规
    "vulnerability": _chk_vulnerability, "reported_issue": _chk_reported_issue, "threat_entity": _chk_threat_entity,
    "filing_number": _chk_filing_number,
}

# 登记为"无额外检查"的类型（旧语料没有对它们做过检查；其余类型都有专门检查）
NO_EXTRA_CHECK_TYPES = frozenset(t for t, f in ENTITY_CHECKS.items() if getattr(f, "no_extra", False))


def registry_problem() -> Optional[str]:
    """登记表与 conventions.ALL_ENTITY_TYPES 是否完全一致；一致返回 None。"""
    reg, want = set(ENTITY_CHECKS), set(ALL_ENTITY_TYPES)
    if reg == want:
        return None
    return "实体类型检查登记表与 ALL_ENTITY_TYPES 不一致：缺少 %s；多出 %s" % (sorted(want - reg), sorted(reg - want))


def _assert_registry() -> None:
    p = registry_problem()
    if p:
        raise RuntimeError("fmtkit.validate 内部错误：" + p)


_assert_registry()


def check_entity(etype: str, value: str, normalized: Optional[str] = None) -> _Res:
    """按类型检查一个埋设值，返回 (问题 | None, fictional_grade)。

    依据：带 normalized 就检查规范值（命名空间与格式），否则检查 value（文本原样）。
    没有登记检查器的类型一律拒绝（默认拒绝）。
    """
    fn = ENTITY_CHECKS.get(etype)
    if fn is None:
        return _bad("实体类型 %r 没有登记检查器（validate 默认拒绝；新类型须先在 ENTITY_CHECKS 登记）" % etype)
    use_norm = isinstance(normalized, str) and bool(normalized.strip())
    s = (normalized if use_norm else value).strip()
    return fn(s, use_norm)


def _planted_value_problem(t: str, v: str) -> Optional[str]:
    """兼容旧接口：只返回问题。"""
    return check_entity(t, v)[0]


def _check_file(root: Path, e: dict, rep: Report, C: dict, cand: List[str], skip_unavailable: bool,
                cand_ctx: Optional[Dict[str, str]] = None) -> Optional[str]:
    """逐文件检查；返回解开该文件所用的候选口令（没有则 None）。"""
    from . import ids
    from .conventions import CREDENTIAL_TYPES, EXTERNAL_FEATURES, HIDDEN_FEATURES, PII_TYPES
    markers = list(C["test_markers"])
    max_file = int(C["max_file_bytes"])
    rp = e["path"]
    fp = root / rp
    try:
        fp.resolve().relative_to(root.resolve())
    except ValueError:
        rep.add(rp, "path", "路径解析后越出行业目录")
        return None
    if not fp.is_file():
        rep.add(rp, "missing", "文件不存在" if not fp.exists() else "路径不是普通文件")
        return None
    data = fp.read_bytes()
    rep.files += 1
    info = {"bytes": len(data)}
    rep.per_file[rp] = info
    if len(data) > max_file:
        rep.add(rp, "size", "文件 %d 字节，超过单文件上限 %d（%.1f MB）" % (len(data), max_file, max_file / 1048576))
    if not data:
        rep.add(rp, "format", "文件为空")
    fmt = e.get("format") if isinstance(e.get("format"), str) else ""
    fi = AB.FORMATS.get(fmt)
    feats = e.get("features") if _str_list(e.get("features")) else []
    risks = e.get("risks") if _str_list(e.get("risks")) else []
    kind = X.sniff(data, rp)
    info["kind"] = kind
    info["appendix_b"] = e.get("appendix_b")
    # ---- 实际格式与扩展名
    if fi:
        enc_ooxml = kind == "ooxml-encrypted" and fmt in AB.OOXML_ENCRYPTED_FORMATS
        if not fi.accepts_kind(kind) and not enc_ooxml:
            rep.add(rp, "format", "文件实际格式（嗅探为 %s）与 format=%s 不符%s" % (
                kind, fmt, "；扩展名伪装时 format 应写真实格式" if "extension_mismatch" in feats else ""))
        if enc_ooxml and "password_required" not in feats:
            rep.add(rp, "feature", "文件是 ECMA-376 加密的 Office 文档，必须声明 password_required")
        ext_match = AB.ext_ok(fmt, rp)
        if "extension_mismatch" in feats:
            if ext_match:
                rep.add(rp, "feature", "声明了 extension_mismatch，但扩展名 %r 与真实格式 %s 相符（伪装不成立）" % (AB.path_ext(rp), fmt))
        elif not ext_match:
            rep.add(rp, "format", "扩展名 %r 与 format=%s 不符（允许：%s）；故意伪装请声明 extension_mismatch" % (
                AB.path_ext(rp), fmt, " ".join(x or "无扩展名" for x in fi.exts)))
    # ---- 解密与抽取
    holder: dict = {}

    def hook(mname, mdata, mkind):
        if mkind in _NESTED_CHECK_KINDS:
            for cat, det in check_structure(mkind, mdata, mname.rsplit("!", 1)[-1], "", holder.get("pw")):
                rep.add(rp, "nested_" + cat, "嵌套成员 %s：%s" % (mname, det))
    ex, pw = _extract_with_candidates(data, rp, cand, hook, cand_ctx)
    if pw is None and kind in ("jks", "jceks") and len(data) > 20:
        # 只有信任证书的 JKS 不加密任何条目，但仍有口令（完整性摘要）：用候选口令核对摘要
        import hashlib
        for c in cand:
            if hashlib.sha1(c.encode("utf-16-be") + b"Mighty Aphrodite" + data[:-20]).digest() == data[-20:]:
                pw = c
                break
    holder["pw"] = pw
    for cat, det in check_structure(kind, data, rp, fmt, pw):
        rep.add(rp, cat, det)
    for cat, det in ex.issues:
        if pw is None and ex.encrypted and ("口令" in det or "password" in det.lower()):
            continue
        rep.add(rp, cat, det)
    unver = list(ex.unverifiable)
    for n in ex.notes:
        rep.notes.append({"path": rp, "note": n})
    info.update(texts=len(ex.texts), encrypted=ex.encrypted, decrypted=ex.decrypted, password_used=pw is not None)
    corpus = ex.corpus()
    # ---- 加密
    inherent = kind in ("kdbx", "pkcs12", "jks", "jceks")
    if "password_required" in feats and not ex.encrypted and not inherent:
        rep.add(rp, "feature", "声明了 password_required，但文件没有加密内容")
    if ex.encrypted and "password_required" not in feats and not inherent:
        rep.add(rp, "feature", "文件含加密内容，但 features 未声明 password_required", "warning")
    if ex.encrypted_parts:
        rep.add(rp, "password", "加密内容（%s）无法用 manifest 中任何 credential 埋设值解开；加密文件的口令应作为 credential "
                "埋设在另一个文件中" % ", ".join(ex.encrypted_parts[:3]),
                "warning" if inherent and not cand else "error")
    # ---- 结构特征
    try:
        from . import features as FD
    except ImportError:
        FD = None
    if FD is not None:
        try:
            det = FD.detect(data, rp, kind, ex, password=pw)
        except Exception as ex_:  # noqa: BLE001
            det = None
            rep.add(rp, "feature", "特征检测失败：%s: %s" % (type(ex_).__name__, ex_), "warning")
        if det is not None:
            info["features_detected"] = sorted(det.found)
            for f in feats:
                if f in det.checkable and f not in det.found:
                    rep.add(rp, "feature", "声明的特征 %s 在文件中找不到%s" % (f, ("（%s）" % det.why[f]) if f in det.why else ""))
            for f in sorted(det.found - set(feats) - det.quiet):
                rep.add(rp, "feature", "文件具备特征 %s，但 features 未声明" % f, "warning")
    # ---- 图片与 ocr_text
    ocr = e.get("ocr_text") if _str_list(e.get("ocr_text")) else None
    ocr_norm = X.normalize("\n".join(ocr)) if ocr else ""
    is_image = kind in X.IMAGE_KINDS
    needs_ocr = is_image or "embedded_image_ocr" in feats or "image_only_pdf" in feats
    if needs_ocr and not (ocr and any(s.strip() for s in ocr)):
        rep.add(rp, "ocr_text", "文件含需要 OCR 的图片，必须提供非空 ocr_text（图片上绘制的全部文字）")
    if is_image and ocr and not any(X.normalize(m) in ocr_norm for m in markers):
        rep.add(rp, "marker", "图片的测试标记应画在角落并出现在 ocr_text 中")
    # ---- 埋设值
    planted = e.get("planted") if isinstance(e.get("planted"), list) else []
    missing_unver = []
    types = set()
    for j, p in enumerate(planted):
        if not isinstance(p, dict) or not _str(p.get("value")):
            continue
        rep.planted_total += 1
        val, t = p["value"], p.get("type", "")
        types.add(t if isinstance(t, str) else repr(t))
        norm = p.get("normalized") if _str(p.get("normalized")) else None
        prob, grade = check_entity(t, val, norm)
        if prob:
            rep.add(rp, "fictional", "planted[%d]：%s" % (j, prob))
        else:
            rep.grades[grade] = rep.grades.get(grade, 0) + 1
            decl = p.get("fictional_grade")
            if isinstance(decl, str) and decl in FICTIONAL_GRADES and decl != grade:
                rep.add(rp, "fictional_grade", "planted[%d]：声明 fictional_grade=%s，检查器算出的级别是 %s（类型 %s）" % (j, decl, grade, t))
        # 复合值（parts）：核验每一段原文；没有 parts 时核验 value 本身
        parts = p.get("parts") if (isinstance(p.get("parts"), list) and p["parts"] and all(_str(x) for x in p["parts"])) else None
        what = "分段" if parts else "值"
        state = []
        for tv in (parts or [val]):
            if is_image:
                if ocr_norm and X.contains(ocr_norm, tv):
                    state.append("ocr")
                else:
                    rep.add(rp, "planted_missing", "图片 planted[%d] 的%s %r 不在 ocr_text 中" % (j, what, tv))
                    state.append("missing")
            elif X.contains(corpus, tv) or _raw_contains(data, tv, kind):
                state.append("text")
            elif ocr_norm and X.contains(ocr_norm, tv) and needs_ocr:
                state.append("ocr")
            elif unver:
                missing_unver.append((j, tv, what))
                state.append("unver")
            else:
                rep.add(rp, "planted_missing", "planted[%d] 的%s %r 没有原样出现在文件的可抽取文本中" % (j, what, tv))
                state.append("missing")
        if all(x in ("text", "ocr") for x in state):
            rep.planted_verified += 1
            if "ocr" in state:
                rep.planted_ocr += 1
    for j, val, what in missing_unver:
        rep.add(rp, "unverifiable", "planted[%d] 的%s %r 无法核验：%s" % (j, what, val, "；".join(unver)),
                "warning" if skip_unavailable else "error")
    if unver:
        rep.unverifiable.append({"path": rp, "reasons": unver})
        if not missing_unver:
            rep.add(rp, "unverifiable", "部分内容无法抽取（埋设值已在其余内容中找到）：%s" % "；".join(unver), "warning")
    # ---- 风险一致性
    if "plaintext_credential" in risks and not (types & CREDENTIAL_TYPES):
        rep.add(rp, "risk", "plaintext_credential 需要埋设凭据类实体（credential / private_key / access_key / connection_string / webhook）")
    if "privileged_account_exposure" in risks and not (types & {"account", "credential"}):
        rep.add(rp, "risk", "privileged_account_exposure 需要埋设 account 或 credential")
    if "sensitive_hidden_content" in risks and not (set(feats) & HIDDEN_FEATURES):
        rep.add(rp, "risk", "sensitive_hidden_content 需要隐藏类特征（隐藏表 / 行 / 列 / 文字 / 幻灯片、批注、修订、备注、文档属性）")
    if "external_reference_honeytoken" in risks and not (set(feats) & EXTERNAL_FEATURES):
        rep.add(rp, "risk", "external_reference_honeytoken 需要外链类特征（external_template、external_image、unc_path、"
                            "pdf_uri_action、pdf_launch_action）；文件里只有主机名、域名或 URL 文本不算外链 / 蜜标")
    if "default_or_weak_password" in risks:
        creds = [p["value"] for p in planted if isinstance(p, dict) and p.get("type") == "credential" and _str(p.get("value"))]
        if pw:
            creds.append(pw)
        if not any(ids.looks_weak(c) for c in creds):
            rep.add(rp, "risk", "声明了 default_or_weak_password，但埋设的口令看不出是默认 / 弱口令", "warning")
    if "bulk_pii_exposure" in risks:
        npii = sum(1 for p in planted if isinstance(p, dict) and p.get("type") in PII_TYPES)
        text = "\n".join(e.get("ocr_text") or []) if is_image else corpus
        nids = _count_personal_ids(text)
        if nids < BULK_PII_MIN and not ("large_table" in feats and npii >= 3):
            rep.add(rp, "risk", "bulk_pii_exposure 需要文件里至少 %d 个不同的个人标识（手机号、身份证号、银行卡号、邮箱），"
                                "实际 %d 个；人员名单类大表格可声明 large_table 并埋设 ≥ 3 个个人信息值" % (BULK_PII_MIN, nids))
    # ---- 测试标记与占位文字
    if not is_image and not _marker_present(markers, corpus, data):
        if ex.encrypted_parts:
            rep.add(rp, "marker", "未能在可解开的内容中找到测试标记（加密部分无法核验）")
        else:
            rep.add(rp, "marker", "文件中找不到测试标记 %s" % " / ".join(markers))
    if _BODY_PLACEHOLDER.search(corpus):
        rep.add(rp, "placeholder", "正文含占位文字（lorem ipsum / 测试测试 等），应写真实感的业务内容")
    # ---- 虚构数据扫描（警告）
    bad = set()
    for m in _URL_RE.finditer(corpus):
        host = m.group(1).split(":")[0].strip("[]").lower()
        if host and host not in _NAMESPACE_HOSTS and not ids.host_allowed(host):
            bad.add("URL 主机 " + host)
    for m in _EMAIL_RE.finditer(corpus):
        if not ids.domain_allowed(m.group(1)):
            bad.add("邮箱域名 " + m.group(1).lower())
    for m in _IPV4_RE.finditer(corpus):
        a = m.group(1)
        if _is_netmask(a):
            continue                      # 点分子网掩码（如 255.255.252.0）不是地址
        if re.search(r"(?:X-Mailer|User-Agent|Version|version|ver\.?|v)\s*[:=]?\s*[A-Za-z ]*[\d.]*$",
                     corpus[max(0, m.start() - 40):m.start()]):
            continue                      # 软件版本号（如 Foxmail 7.2.25.228）不是地址
        if not ids.ip_allowed(a) and not a.startswith(("0.", "1.0.", "2.0.", "3.0.")):
            bad.add("IPv4 " + a)
    dl = sorted({m.group(1).lower() for m in _DEEPLINK_RE.finditer(corpus)})
    if dl:
        rep.add(rp, "fictional", "正文中出现真实应用的深链 scheme：%s（会在设备上唤起真实应用，README 第 3 条；自定义深链用虚构单位拼音加 app）"
                % "、".join(x + "://" for x in dl[:6]), "warning")
    for m in re.finditer(r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b", corpus):
        if m.group(0) != "AKIAIOSFODNN7EXAMPLE":
            rep.add(rp, "fictional", "AWS 访问密钥 %s 不是官方示例值 AKIAIOSFODNN7EXAMPLE（README 第 5 条）" % m.group(0))
            break
    if bad:
        rep.add(rp, "fictional", "正文中出现非保留的地址：%s" % "、".join(sorted(bad)[:6]), "warning")
    return pw


def _raw_contains(data: bytes, val: str, kind: str) -> bool:
    """原始字节匹配：仅用于文本类与未知二进制（压缩格式的原始字节没有意义）。"""
    if kind not in X.TEXT_KINDS and kind not in ("text", "binary", "rtf", "evtx", "mdb", "accdb", "jks", "jceks", "cfb", "vba"):
        return False
    v = unicodedata.normalize("NFC", val)
    for enc in ("utf-8", "gb18030", "utf-16-le", "utf-16-be"):
        try:
            if v.encode(enc) in data:
                return True
        except UnicodeEncodeError:
            pass
    return False


# ===========================================================================
# CLI
# ===========================================================================

def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="python -m fmtkit.validate",
                                 description="校验行业目录 corpus/<行业>/：manifest、格式完整性、埋设值、特征、风险、测试标记、覆盖要求")
    ap.add_argument("dirs", nargs="+", help="行业目录（含 manifest.json）")
    ap.add_argument("--json", action="store_true", help="输出机器可读 JSON")
    ap.add_argument("--strict", action="store_true", help="警告也视为失败（收尾时使用）")
    ap.add_argument("--allow-incomplete", action="store_true", help="生成过程中使用：覆盖要求不足只报警告")
    ap.add_argument("--allow-unlisted", action="store_true", help="目录中未登记的文件降级为警告")
    ap.add_argument("--skip-unavailable", action="store_true", help="因缺外部工具而无法核验的埋设值降级为警告")
    ap.add_argument("--no-generator-check", action="store_true", help="不检查 generator 脚本是否存在")
    ap.add_argument("--quiet", action="store_true", help="只输出错误与汇总")
    a = ap.parse_args(argv)
    try:
        sys.stdout.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
    except Exception:  # noqa: BLE001
        pass
    reps = [validate_dir(d, a.allow_unlisted, a.skip_unavailable, a.allow_incomplete, not a.no_generator_check)
            for d in a.dirs]
    ok = all(r.ok and (not a.strict or not r.warnings) for r in reps)
    if a.json:
        out = [r.to_json() for r in reps]
        print(json.dumps(out[0] if len(out) == 1 else out, ensure_ascii=False, indent=2))
    else:
        for r in reps:
            if len(reps) > 1:
                print("== %s ==" % r.root)
            if a.quiet:
                for p in r.errors:
                    print(p.line())
                print(r.render().rsplit("\n", 1)[-1])
            else:
                print(r.render())
        if a.strict and any(r.warnings for r in reps) and all(r.ok for r in reps):
            print("--strict：存在警告，视为未通过")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
