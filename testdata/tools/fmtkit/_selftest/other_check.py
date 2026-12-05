"""other 模块的独立验证脚本：python3 -m fmtkit._selftest.other_check [输出目录]

做的事：
 1. 用 _selftest/other.run 生成两遍样本，逐字节比较（确定性）。
 2. 用本脚本自写的独立解析逻辑（zip + ElementTree、sqlite3、自写 RTF 解析器、OFD 文字抽取器）
    抽取每个样本的文字，核对 Artifact.texts、planted 值与测试标记都能被抽取到。
 3. 结构校验：
    ODF  mimetype 为第一个条目、STORED、无 extra field、无数据描述符；manifest 覆盖所有部件且无多余；XML 良好格式。
    OFD  XML 良好格式、命名空间、DocRoot / PublicRes / BaseLoc 路径存在、ID 全文档唯一、MaxUnitID 正确、
         Font 引用存在、DeltaX 个数 = 字符数 - 1。
    VSDX 每个部件都有内容类型、每条关系目标存在、Override 无悬空、形状单元格与 Connects 引用正确。
    drawio 根单元 0/1、id 唯一、edge 的 source/target 存在、压缩写法往返一致。
    RTF  纯 ASCII、花括号配平、\\u 参数在有符号 16 位范围、字体表含 \\fcharset134 宋体。
    SQLite sqlite3 读回逐行比较、integrity_check、两次生成字节一致、normalize_header 后仍可读。
 4. 若本机有 LibreOffice（soffice）与 pdftotext：把 odt/ods/odp/rtf/vsdx 转 PDF 抽文字，检查可见内容在、
    隐藏内容不在；ods→xlsx 检查隐藏表 state；odp→pptx 检查备注与隐藏页；odt/rtf→docx 检查批注与隐藏文字。
任何一项失败都会累计到 FAIL 列表，最后非零退出。
"""
from __future__ import annotations

import html
import os
import random
import re
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

from ..conventions import TEST_MARKER
from ..manifest import ManifestBuilder
from .. import odf, other
from . import other as st

FAILS: list = []
NOTES: list = []


def check(cond, msg):
    if cond:
        NOTES.append("OK   " + msg)
    else:
        FAILS.append("FAIL " + msg)
        print("FAIL " + msg)


def squash(s: str) -> str:
    return re.sub(r"\s+", "", s)


# ---------------------------------------------------------------------------
# ODF
# ---------------------------------------------------------------------------
NS_TEXT = "urn:oasis:names:tc:opendocument:xmlns:text:1.0"
NS_OFFICE = "urn:oasis:names:tc:opendocument:xmlns:office:1.0"
NS_TABLE = "urn:oasis:names:tc:opendocument:xmlns:table:1.0"
NS_STYLE = "urn:oasis:names:tc:opendocument:xmlns:style:1.0"
NS_PRES = "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"
NS_DRAW = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
NS_MAN = "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"


def odf_para_text(el) -> str:
    out = [el.text or ""]
    for ch in el:
        tag = ch.tag
        if tag == "{%s}s" % NS_TEXT:
            out.append(" " * int(ch.get("{%s}c" % NS_TEXT, "1")))
        elif tag == "{%s}tab" % NS_TEXT:
            out.append("\t")
        elif tag == "{%s}line-break" % NS_TEXT:
            out.append("\n")
        elif tag == "{%s}annotation" % NS_OFFICE:
            pass
        else:
            out.append(odf_para_text(ch))
        out.append(ch.tail or "")
    return "".join(out)


def odf_extract(data: bytes) -> str:
    z = zipfile.ZipFile(__import__("io").BytesIO(data))
    chunks = []
    for name in ("content.xml", "styles.xml", "meta.xml"):
        root = ET.fromstring(z.read(name))
        for el in root.iter():
            if el.tag in ("{%s}p" % NS_TEXT, "{%s}h" % NS_TEXT):
                chunks.append(odf_para_text(el))
            for k, v in el.attrib.items():
                if k.endswith("}name") or k.endswith("}formula"):
                    chunks.append(v)
        for el in root.iter("{http://purl.org/dc/elements/1.1/}creator"):
            chunks.append(el.text or "")
        if name == "meta.xml":
            meta = root.find("{%s}meta" % NS_OFFICE)
            for el in meta:
                chunks.append(el.text or "")
                for k, v in el.attrib.items():
                    chunks.append(v)
    return "\n".join(chunks)


def odf_structure(name: str, data: bytes, mime: str):
    check(data[:4] == b"PK\x03\x04", "%s: zip 本地头签名" % name)
    flags, method = struct.unpack("<HH", data[6:10])
    nlen, xlen = struct.unpack("<HH", data[26:30])
    fname = data[30:30 + nlen]
    check(fname == b"mimetype", "%s: 第一个条目是 mimetype" % name)
    check(method == 0, "%s: mimetype STORED（method=%d）" % (name, method))
    check(xlen == 0, "%s: mimetype 本地头无 extra field（len=%d）" % (name, xlen))
    check(flags & 0x08 == 0, "%s: mimetype 无数据描述符标志" % name)
    check(data[30 + nlen + xlen:30 + nlen + xlen + len(mime)] == mime.encode(), "%s: mimetype 内容=%s" % (name, mime))
    z = zipfile.ZipFile(__import__("io").BytesIO(data))
    infos = z.infolist()
    check(infos[0].filename == "mimetype" and infos[0].extra == b"" and infos[0].compress_type == 0,
          "%s: 中央目录 mimetype 无 extra 且 STORED" % name)
    check(z.read("mimetype") == mime.encode(), "%s: mimetype 无换行" % name)
    man = ET.fromstring(z.read("META-INF/manifest.xml"))
    entries = {e.get("{%s}full-path" % NS_MAN): e.get("{%s}media-type" % NS_MAN) for e in man}
    check(entries.get("/") == mime, "%s: manifest 根条目 media-type" % name)
    check(man.get("{%s}version" % NS_MAN) in ("1.2", "1.3"), "%s: manifest:version" % name)
    parts = {i.filename for i in infos} - {"mimetype", "META-INF/manifest.xml"}
    listed = set(entries) - {"/"}
    check(parts == listed, "%s: manifest 覆盖全部部件且无多余（%s）" % (name, sorted(parts ^ listed)))
    check(all(entries[p] for p in listed), "%s: manifest 每项都有 media-type" % name)
    for p in parts:
        if p.endswith(".xml"):
            try:
                r = ET.fromstring(z.read(p))
                check(r.get("{%s}version" % NS_OFFICE) in ("1.2", "1.3"), "%s: %s office:version" % (name, p))
            except ET.ParseError as e:
                check(False, "%s: %s XML 良好格式 %s" % (name, p, e))
    return z


# ---------------------------------------------------------------------------
# OFD
# ---------------------------------------------------------------------------
NS_OFD = "{http://www.ofdspec.org/2016}"


def expand_delta(s: str) -> list:
    toks = s.split()
    out = []
    i = 0
    while i < len(toks):
        if toks[i] == "g":
            out += [float(toks[i + 2])] * int(toks[i + 1])
            i += 3
        else:
            out.append(float(toks[i]))
            i += 1
    return out


def ofd_check(name: str, data: bytes) -> str:
    z = zipfile.ZipFile(__import__("io").BytesIO(data))
    names = set(z.namelist())
    trees = {}
    for n in names:
        try:
            trees[n] = ET.fromstring(z.read(n))
        except ET.ParseError as e:
            check(False, "%s: %s XML 良好格式 %s" % (name, n, e))
    root = trees["OFD.xml"]
    check(root.tag == NS_OFD + "OFD" and root.get("DocType") == "OFD" and root.get("Version") == "1.0",
          "%s: OFD.xml 根元素 ofd:OFD DocType=OFD Version=1.0" % name)
    info = root.find(NS_OFD + "DocBody/" + NS_OFD + "DocInfo")
    for tag in ("DocID", "Title", "Author", "CreationDate", "Creator"):
        check(info.find(NS_OFD + tag) is not None and (info.find(NS_OFD + tag).text or ""),
              "%s: DocInfo/%s 存在" % (name, tag))
    order = [c.tag.replace(NS_OFD, "") for c in info]
    std = ["DocID", "Title", "Author", "Subject", "Abstract", "CreationDate", "ModDate", "DocUsage", "Cover",
           "Keywords", "Creator", "CreatorVersion", "CustomDatas"]
    check(order == [t for t in std if t in order], "%s: DocInfo 子元素顺序符合 CT_DocInfo" % name)
    check(re.fullmatch(r"[0-9a-f]{32}", info.find(NS_OFD + "DocID").text) is not None, "%s: DocID 32 位十六进制" % name)
    check(re.fullmatch(r"\d{4}-\d{2}-\d{2}", info.find(NS_OFD + "CreationDate").text) is not None,
          "%s: CreationDate 为 xs:date" % name)
    docroot = root.find(NS_OFD + "DocBody/" + NS_OFD + "DocRoot").text
    check(docroot in names, "%s: DocRoot %s 存在" % (name, docroot))
    base = docroot.rsplit("/", 1)[0] + "/"
    doc = trees[docroot]
    cd = doc.find(NS_OFD + "CommonData")
    check([c.tag.replace(NS_OFD, "") for c in cd][:3] == ["MaxUnitID", "PageArea", "PublicRes"],
          "%s: CommonData 子元素顺序" % name)
    pub = base + cd.find(NS_OFD + "PublicRes").text
    check(pub in names, "%s: PublicRes %s 存在" % (name, pub))
    ids = []
    font_ids = set()
    for f in trees[pub].iter(NS_OFD + "Font"):
        ids.append(int(f.get("ID")))
        font_ids.add(f.get("ID"))
        check(bool(f.get("FontName")) and bool(f.get("FamilyName")), "%s: Font %s 有 FontName/FamilyName" % (name, f.get("ID")))
    check("宋体" in [f.get("FamilyName") for f in trees[pub].iter(NS_OFD + "Font")], "%s: 字体表含 宋体" % name)
    texts = []
    pages = doc.findall(NS_OFD + "Pages/" + NS_OFD + "Page")
    check(len(pages) >= 1, "%s: 至少一页（%d）" % (name, len(pages)))
    bad_delta = 0
    for p in pages:
        ids.append(int(p.get("ID")))
        loc = base + p.get("BaseLoc")
        check(loc in names, "%s: Page BaseLoc %s 存在" % (name, loc))
        pr = trees[loc]
        check(pr.tag == NS_OFD + "Page", "%s: %s 根元素 ofd:Page" % (name, loc))
        for el in pr.iter():
            if el.get("ID") is not None:
                ids.append(int(el.get("ID")))
        for to in pr.iter(NS_OFD + "TextObject"):
            check(to.get("Font") in font_ids, "%s: TextObject %s 的 Font 引用存在" % (name, to.get("ID"))) \
                if to.get("Font") not in font_ids else None
            bx = [float(v) for v in to.get("Boundary").split()]
            if len(bx) != 4 or bx[2] <= 0 or bx[3] <= 0:
                check(False, "%s: Boundary 格式 %s" % (name, to.get("Boundary")))
            for tc in to.findall(NS_OFD + "TextCode"):
                t = tc.text or ""
                d = tc.get("DeltaX")
                n = len(expand_delta(d)) if d else 0
                if n != max(0, len(t) - 1):
                    bad_delta += 1
                texts.append(t)
    check(bad_delta == 0, "%s: 所有 TextCode 的 DeltaX 个数 = 字符数 - 1" % name)
    check(len(ids) == len(set(ids)), "%s: 全文档 ID 唯一（%d 个）" % (name, len(ids)))
    check(sorted(ids) == list(range(1, len(ids) + 1)), "%s: ID 从 1 连续递增" % name)
    check(int(cd.find(NS_OFD + "MaxUnitID").text) == max(ids), "%s: MaxUnitID=%s 等于最大 ID" % (name, max(ids)))
    for el in info.iter():
        if el.text and el.text.strip():
            texts.append(el.text)
        for v in el.attrib.values():
            texts.append(v)
    NOTES.append("INFO %s: %d 页，%d 个 ID" % (name, len(pages), len(ids)))
    return "\n".join(texts)


# ---------------------------------------------------------------------------
# VSDX
# ---------------------------------------------------------------------------
NS_V = "{http://schemas.microsoft.com/office/visio/2012/main}"
NS_PR = "{http://schemas.openxmlformats.org/package/2006/relationships}"
NS_CT = "{http://schemas.openxmlformats.org/package/2006/content-types}"


def _resolve(src_part: str, target: str) -> str:
    if target.startswith("/"):
        return target[1:]
    d = src_part.rsplit("/", 1)[0] if "/" in src_part else ""
    parts = (d.split("/") if d else []) + target.split("/")
    out = []
    for p in parts:
        if p == "..":
            out.pop()
        elif p and p != ".":
            out.append(p)
    return "/".join(out)


def vsdx_check(name: str, data: bytes) -> str:
    z = zipfile.ZipFile(__import__("io").BytesIO(data))
    names = z.namelist()
    check(names[0] == "[Content_Types].xml", "%s: [Content_Types].xml 为第一个条目" % name)
    ct = ET.fromstring(z.read("[Content_Types].xml"))
    defaults = {d.get("Extension").lower(): d.get("ContentType") for d in ct.findall(NS_CT + "Default")}
    overrides = {o.get("PartName")[1:]: o.get("ContentType") for o in ct.findall(NS_CT + "Override")}
    check(all(p in names for p in overrides), "%s: Override 无悬空部件" % name)
    for n in names:
        if n == "[Content_Types].xml":
            continue
        ext = n.rsplit(".", 1)[-1].lower()
        check(n in overrides or ext in defaults, "%s: %s 有内容类型" % (name, n)) if not (n in overrides or ext in defaults) else None
        try:
            ET.fromstring(z.read(n))
        except ET.ParseError as e:
            check(False, "%s: %s XML 良好格式 %s" % (name, n, e))
    check(overrides.get("visio/document.xml") == "application/vnd.ms-visio.drawing.main+xml", "%s: document 内容类型" % name)
    check(overrides.get("visio/pages/pages.xml") == "application/vnd.ms-visio.pages+xml", "%s: pages 内容类型" % name)
    rel_ok = True
    rels_by_part = {}
    for n in names:
        if not n.endswith(".rels"):
            continue
        d, f = n.rsplit("/_rels/", 1) if "/_rels/" in n else ("", n.split("_rels/", 1)[1])
        src = (d + "/" if d else "") + f[:-5]
        rr = {}
        for r in ET.fromstring(z.read(n)):
            if r.get("TargetMode") == "External":
                continue
            tgt = _resolve(src, r.get("Target"))
            rr[r.get("Id")] = (r.get("Type"), tgt)
            if tgt not in names:
                rel_ok = False
                check(False, "%s: 关系 %s→%s 目标存在" % (name, n, tgt))
        rels_by_part[src] = rr
    check(rel_ok, "%s: 所有关系目标都存在" % name)
    root_types = {t for t, _ in rels_by_part.get("", {}).values()}
    check("http://schemas.microsoft.com/visio/2010/relationships/document" in root_types, "%s: 根关系指向 visio document" % name)
    pages = ET.fromstring(z.read("visio/pages/pages.xml"))
    texts = []
    for pg in pages.findall(NS_V + "Page"):
        texts.append(pg.get("Name"))
        rid = pg.find(NS_V + "Rel").get("{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id")
        typ, part = rels_by_part["visio/pages/pages.xml"][rid]
        check(typ.endswith("/visio/2010/relationships/page"), "%s: 页关系类型" % name)
        cells = {c.get("N") for c in pg.find(NS_V + "PageSheet").findall(NS_V + "Cell")}
        check({"PageWidth", "PageHeight"} <= cells, "%s: PageSheet 含 PageWidth/PageHeight" % name)
        pc = ET.fromstring(z.read(part))
        shapes = pc.findall(NS_V + "Shapes/" + NS_V + "Shape")
        sids = [s.get("ID") for s in shapes]
        check(len(sids) == len(set(sids)), "%s: %s 形状 ID 唯一" % (name, part))
        for s in shapes:
            cs = {c.get("N") for c in s.findall(NS_V + "Cell")}
            one_d = "BeginX" in cs
            need = {"PinX", "PinY", "Width", "Height", "LocPinX", "LocPinY"} | (
                {"BeginX", "BeginY", "EndX", "EndY"} if one_d else set())
            if not need <= cs:
                check(False, "%s: 形状 %s 缺少单元格 %s" % (name, s.get("ID"), need - cs))
            if s.find(NS_V + "Section[@N='Geometry']") is None:
                check(False, "%s: 形状 %s 有 Geometry" % (name, s.get("ID")))
            t = s.find(NS_V + "Text")
            if t is not None:
                texts.append("".join(t.itertext()))
            for row in s.findall(NS_V + "Section[@N='Property']/" + NS_V + "Row"):
                for c in row.findall(NS_V + "Cell"):
                    if c.get("N") in ("Value", "Label"):
                        texts.append(c.get("V"))
        conns = pc.findall(NS_V + "Connects/" + NS_V + "Connect")
        check(all(c.get("FromSheet") in sids and c.get("ToSheet") in sids for c in conns),
              "%s: %s Connects 引用的形状都存在（%d 条）" % (name, part, len(conns)))
    for p in ("docProps/core.xml", "docProps/app.xml"):
        for el in ET.fromstring(z.read(p)).iter():
            if el.text and el.text.strip():
                texts.append(el.text)
    return "\n".join(texts)


# ---------------------------------------------------------------------------
# drawio
# ---------------------------------------------------------------------------

def drawio_check(name: str, data: bytes) -> str:
    root = ET.fromstring(data)
    check(root.tag == "mxfile" and root.get("host") and root.get("agent") and root.get("version"),
          "%s: mxfile host/agent/version" % name)
    texts = []
    for d in root.findall("diagram"):
        texts.append(d.get("name"))
        gm = d.find("mxGraphModel")
        if gm is None:
            gm = ET.fromstring(other.decode_drawio_diagram(d.text.strip()))
        r = gm.find("root")
        cells = {}
        for el in r:
            cell = el if el.tag == "mxCell" else el.find("mxCell")
            cid = el.get("id")
            check(cid not in cells, "%s: id %s 唯一" % (name, cid)) if cid in cells else None
            cells[cid] = (el, cell)
        check("0" in cells and cells["1"][1].get("parent") == "0", "%s: 根单元 0 与 1" % name)
        for cid, (el, cell) in cells.items():
            if cid in ("0", "1"):
                continue
            if cell.get("parent") not in cells:
                check(False, "%s: %s parent 存在" % (name, cid))
            label = el.get("label") if el.tag == "object" else cell.get("value")
            if label:
                texts.append(html.unescape(label.replace("<br>", "\n")))
            if el.tag == "object":
                for k, v in el.attrib.items():
                    if k not in ("id", "label"):
                        texts += [k, v]
            if cell.get("edge") == "1":
                if not (cell.get("source") in cells and cell.get("target") in cells):
                    check(False, "%s: 边 %s 端点存在" % (name, cid))
            elif cell.get("vertex") == "1":
                g = cell.find("mxGeometry")
                if g is None or g.get("as") != "geometry":
                    check(False, "%s: 节点 %s 有 mxGeometry" % (name, cid))
        NOTES.append("INFO %s: 页 %s 共 %d 个单元" % (name, d.get("name"), len(cells)))
    return "\n".join(texts)


# ---------------------------------------------------------------------------
# RTF：独立解析器
# ---------------------------------------------------------------------------
_DESTS = {"fonttbl", "colortbl", "stylesheet", "info", "title", "subject", "author", "manager", "company",
          "operator", "category", "keywords", "doccomm", "creatim", "revtim", "header", "footer", "annotation",
          "atnid", "atnauthor", "falt", "version", "edmins"}
_TOKEN = re.compile(r"\\([a-z]+)(-?\d+)? ?|\\'([0-9a-fA-F]{2})|\\(.)|([{}])|([^\\{}\r\n]+)|[\r\n]+", re.S)


def rtf_parse(data: bytes) -> dict:
    s = data.decode("ascii")
    stack = []
    st_ = {"dest": "body", "skip": False, "uc": 1, "hidden": False}
    out = {}
    hidden_out = []
    pending_bytes = bytearray()
    skip_n = 0
    group_start = False

    def emit(t):
        if st_["skip"]:
            return
        out.setdefault(st_["dest"], []).append(t)
        if st_["dest"] == "body" and st_["hidden"]:
            hidden_out.append(t)

    def flush():
        if pending_bytes:
            emit(bytes(pending_bytes).decode("gbk"))
            pending_bytes.clear()

    for m in _TOKEN.finditer(s):
        word, arg, hexb, sym, brace, text = m.groups()
        if hexb is not None:
            if skip_n:
                skip_n -= 1
                continue
            pending_bytes.append(int(hexb, 16))
            group_start = False
            continue
        flush()
        if brace == "{":
            stack.append(dict(st_))
            group_start = True
            skip_n = 0
            continue
        if brace == "}":
            st_ = stack.pop()
            group_start = False
            skip_n = 0
            continue
        if text is not None:
            if skip_n:
                k = min(skip_n, len(text))
                text = text[k:]
                skip_n -= k
            if text:
                emit(text)
            group_start = False
            continue
        if sym is not None:
            if sym == "*":
                st_["star"] = True
                continue
            if sym in "\\{}":
                emit(sym)
            elif sym == "~":
                emit("\u00a0")
            group_start = False
            continue
        if word is None:
            continue
        if word in _DESTS and (group_start or st_.get("star")):
            st_["dest"] = word
            st_["skip"] = False
            st_["star"] = False
            group_start = False
            continue
        if st_.get("star"):
            st_["skip"] = True
            st_["star"] = False
            continue
        group_start = False
        if word == "u":
            n = int(arg)
            emit(chr(n + 65536 if n < 0 else n))
            skip_n = st_["uc"]
        elif word == "uc":
            st_["uc"] = int(arg)
        elif word in ("par", "line", "row", "page"):
            emit("\n")
        elif word == "cell":
            emit("\t")
        elif word == "tab":
            emit("\t")
        elif word == "v":
            st_["hidden"] = arg != "0"
        elif word == "plain":
            st_["hidden"] = False
        elif word in ("yr", "mo", "dy", "hr", "min", "sec") and st_["dest"] in ("creatim", "revtim"):
            emit("%s=%s;" % (word, arg))
    flush()

    def fix(chs):
        return "".join(chs).encode("utf-16-le", "surrogatepass").decode("utf-16-le")

    res = {k: fix(v) for k, v in out.items()}
    res["_hidden"] = fix(hidden_out)
    return res


def rtf_check(name: str, data: bytes) -> dict:
    check(all(b < 0x80 for b in data), "%s: 纯 ASCII" % name)
    depth = 0
    ok = True
    i = 0
    s = data.decode("ascii")
    while i < len(s):
        c = s[i]
        if c == "\\":
            i += 2
            continue
        if c == "{":
            depth += 1
        elif c == "}":
            depth -= 1
            if depth < 0:
                ok = False
        i += 1
    check(ok and depth == 0, "%s: 花括号配平" % name)
    us = [int(x) for x in re.findall(r"\\u(-?\d+)\?", s)]
    check(us and all(-32768 <= u <= 32767 for u in us), "%s: \\u 参数均在有符号 16 位范围（%d 个）" % (name, len(us)))
    check(s.startswith("{\\rtf1\\ansi\\ansicpg936\\deff0"), "%s: 文件头 \\rtf1\\ansi\\ansicpg936\\deff0" % name)
    p = rtf_parse(data)
    check("宋体" in p.get("fonttbl", "") and "\\fcharset134" in s, "%s: 字体表含 \\fcharset134 宋体（GBK 转义还原）" % name)
    return p


# ---------------------------------------------------------------------------
# SQLite
# ---------------------------------------------------------------------------

def sqlite_check(name: str, data: bytes):
    fd, tmp = tempfile.mkstemp(suffix=".sqlite")
    os.close(fd)
    Path(tmp).write_bytes(data)
    try:
        con = sqlite3.connect(tmp)
        check(con.execute("PRAGMA integrity_check").fetchone()[0] == "ok", "%s: integrity_check ok" % name)
        tabs = [r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")]
        texts = list(tabs)
        for t in tabs:
            texts += [r[1] for r in con.execute('PRAGMA table_info("%s")' % t)]
            for row in con.execute('SELECT * FROM "%s"' % t):
                texts += [str(v) for v in row if v is not None and not isinstance(v, bytes)]
        con.close()
    finally:
        os.unlink(tmp)
    return tabs, "\n".join(texts)


def sqlite_roundtrip():
    tables = {
        "users": {"columns": [("id", "INTEGER PRIMARY KEY"), ("name", "TEXT"), ("score", "REAL"), ("avatar", "BLOB"),
                              ("born", "TEXT")],
                  "rows": [(1, "张三", 90.5, b"\x00\x01\xff", __import__("datetime").date(1990, 1, 2)),
                           {"id": 2, "name": "李四"}, (3, "O'Brien \"q\"", -1.0, None, None)]},
        "空表": {"columns": ["a", "b"], "rows": []},
    }
    a = other.make_sqlite(tables=tables, page_size=1024, user_version=7, application_id=0x0F00BA4)
    b = other.make_sqlite(tables=tables, page_size=1024, user_version=7, application_id=0x0F00BA4)
    check(a.data == b.data, "sqlite: 同机两次生成字节一致（%d 字节）" % len(a.data))
    h = other.sqlite_header_info(a.data)
    check(h["page_size"] == 1024 and h["user_version"] == 7 and h["application_id"] == 0x0F00BA4,
          "sqlite: 头部 page_size/user_version/application_id")
    check(h["change_counter"] == h["version_valid_for"], "sqlite: change counter = version-valid-for")
    NOTES.append("INFO sqlite 头部：%r（库版本 %s）" % (h, sqlite3.sqlite_version))
    fd, tmp = tempfile.mkstemp(suffix=".sqlite")
    os.close(fd)
    try:
        Path(tmp).write_bytes(a.data)
        con = sqlite3.connect(tmp)
        rows = con.execute('SELECT id, name, score, avatar, born FROM "users" ORDER BY id').fetchall()
        check(rows == [(1, "张三", 90.5, b"\x00\x01\xff", "1990-01-02"), (2, "李四", None, None, None),
                       (3, "O'Brien \"q\"", -1.0, None, None)], "sqlite: users 表逐行读回一致")
        check(con.execute('SELECT count(*) FROM "空表"').fetchone()[0] == 0, "sqlite: 中文表名空表存在")
        mk = con.execute("SELECT marker FROM test_sample_marker").fetchone()[0]
        check(TEST_MARKER in mk, "sqlite: 标记表含测试标记")
        con.close()
        mem = sqlite3.connect(":memory:")
        mem.executescript(a.meta["sql_dump"])
        check(mem.execute('SELECT name FROM "users" WHERE id=3').fetchone()[0] == "O'Brien \"q\"",
              "sqlite: meta.sql_dump 可执行重建")
        n = other.make_sqlite(tables=tables, page_size=1024, normalize_header=True)
        Path(tmp).write_bytes(n.data)
        con = sqlite3.connect(tmp)
        check(con.execute("PRAGMA integrity_check").fetchone()[0] == "ok", "sqlite: normalize_header 后 integrity_check ok")
        hn = other.sqlite_header_info(n.data)
        check(hn["change_counter"] == 1 and hn["version_valid_for"] == 1 and hn["sqlite_version_number"] == 3045001,
              "sqlite: normalize_header 字段生效")
        con.execute("INSERT INTO users(id,name) VALUES (9,'x')")
        con.commit()
        con.close()
        check(True, "sqlite: normalize_header 文件可继续写入")
    finally:
        os.unlink(tmp)


# ---------------------------------------------------------------------------
# LibreOffice
# ---------------------------------------------------------------------------

def soffice(src: Path, fmt: str, outdir: Path) -> Path:
    outdir.mkdir(parents=True, exist_ok=True)
    cmd = ["soffice", "--headless", "-env:UserInstallation=file:///tmp/lo_other", "--convert-to", fmt,
           "--outdir", str(outdir), str(src)]
    subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=300)
    out = outdir / (src.stem + "." + fmt.split(":")[0])
    return out


def pdftext(pdf: Path) -> str:
    r = subprocess.run(["pdftotext", "-enc", "UTF-8", str(pdf), "-"], stdout=subprocess.PIPE, timeout=120)
    return r.stdout.decode("utf-8", "replace")


def pdfpages(pdf: Path) -> int:
    try:
        r = subprocess.run(["pdfinfo", str(pdf)], stdout=subprocess.PIPE, timeout=60)
        m = re.search(r"Pages:\s+(\d+)", r.stdout.decode())
        return int(m.group(1)) if m else -1
    except FileNotFoundError:
        return -1


def lo_checks(root: Path, work: Path):
    if not shutil.which("soffice") or not shutil.which("pdftotext"):
        NOTES.append("SKIP 无 soffice/pdftotext，跳过 LibreOffice 验证")
        return
    o = root / "other"
    # ODT
    pdf = soffice(o / "项目周报.odt", "pdf", work)
    t = squash(pdftext(pdf)) if pdf.exists() else ""
    check(pdf.exists(), "LO: odt→pdf 转换成功")
    check(squash("数据中心迁移项目周报（第 21 周）") in t and "网络割接" in t and "澜川商业银行股份有限公司内部资料" in t,
          "LO: odt PDF 含标题、表格、页眉中文")
    check(st.ODT_HIDDEN_PASSWORD not in t, "LO: odt 隐藏段落不出现在 PDF")
    check(pdfpages(pdf) == 2, "LO: odt 分页后 PDF 为 2 页（%d）" % pdfpages(pdf))
    dx = soffice(o / "项目周报.odt", "docx", work)
    z = zipfile.ZipFile(dx)
    check("word/comments.xml" in z.namelist() and st.ODT_COMMENT_ACCOUNT in z.read("word/comments.xml").decode(),
          "LO: odt→docx 批注保留")
    d = z.read("word/document.xml").decode()
    check(st.ODT_HIDDEN_PASSWORD in d and "<w:vanish/>" in d, "LO: odt→docx 隐藏段落为 w:vanish")
    core = z.read("docProps/core.xml").decode()
    check("数据中心迁移项目周报" in core and "王工" in core, "LO: odt 文档属性（title/creator）被识别")
    # ODS
    pdf = soffice(o / "资产台账.ods", "pdf", work)
    t = squash(pdftext(pdf)) if pdf.exists() else ""
    check(pdf.exists() and st.ODS_VISIBLE_IP in t and "服务器资产台账" in t, "LO: ods→pdf 含可见表中文与 IP")
    check(st.ODS_HIDDEN_PASSWORD not in t, "LO: ods 隐藏表不打印")
    xl = soffice(o / "资产台账.ods", "xlsx", work)
    z = zipfile.ZipFile(xl)
    wb = z.read("xl/workbook.xml").decode()
    check(re.search(r'<sheet name="账号口令"[^>]*state="hidden"', wb) is not None, "LO: ods→xlsx 隐藏表 state=hidden")
    check(re.search(r'<sheet name="资产台账"[^>]*state="visible"', wb) is not None, "LO: ods→xlsx 可见表 state=visible")
    s1 = z.read("xl/worksheets/sheet1.xml").decode()
    check('<mergeCell ref="A1:D1"/>' in s1, "LO: ods 合并单元格 A1:D1")
    check("COUNTA(A3:A8)" in s1, "LO: ods 公式被识别")
    check(any("comments" in n for n in z.namelist()), "LO: ods 单元格批注保留")
    # ODP
    pdf = soffice(o / "季度汇报.odp", "pdf", work)
    t = squash(pdftext(pdf)) if pdf.exists() else ""
    check(pdf.exists() and "2024年二季度运维汇报" in t and "下季度计划" in t, "LO: odp→pdf 含中文标题")
    check("Server=10.20.1.15" not in t, "LO: odp 隐藏页不导出到 PDF")
    check(pdfpages(pdf) == 3, "LO: odp PDF 3 页（4 页中 1 页隐藏）（%d）" % pdfpages(pdf))
    px = soffice(o / "季度汇报.odp", "pptx", work)
    z = zipfile.ZipFile(px)
    notes = [n for n in z.namelist() if re.fullmatch(r"ppt/notesSlides/notesSlide\d+\.xml", n)]
    check(any(st.ODP_NOTES_TOKEN in z.read(n).decode() for n in notes), "LO: odp→pptx 演讲者备注保留")
    hid = [n for n in z.namelist() if re.fullmatch(r"ppt/slides/slide\d+\.xml", n) and 'show="0"' in z.read(n).decode()]
    check(len(hid) == 1 and "Server=10.20.1.15" in z.read(hid[0]).decode(), "LO: odp→pptx 隐藏页 show=0（%s）" % hid)
    # RTF
    pdf = soffice(o / "运维手册.rtf", "pdf", work)
    t = squash(pdftext(pdf)) if pdf.exists() else ""
    check(pdf.exists() and "数据库运维手册" in t and st.RTF_TABLE_PASSWORD in t and "内部资料注意保密" in t,
          "LO: rtf→pdf 含中文标题、表格、页眉")
    check(st.RTF_HIDDEN_PASSWORD not in t and "13700137000" not in t, "LO: rtf 隐藏文字不出现在 PDF")
    dx = soffice(o / "运维手册.rtf", "docx", work)
    z = zipfile.ZipFile(dx)
    d = z.read("word/document.xml").decode()
    check(st.RTF_HIDDEN_PASSWORD in d and "<w:vanish/>" in d, "LO: rtf→docx 隐藏文字为 w:vanish")
    check("<w:tbl>" in d and d.count("<w:tr") >= 3, "LO: rtf→docx 表格 3 行")
    check("word/comments.xml" in z.namelist() and "隐藏口令请在下次修订时删除" in z.read("word/comments.xml").decode(),
          "LO: rtf→docx 批注保留")
    core = z.read("docProps/core.xml").decode()
    app = z.read("docProps/app.xml").decode()
    check("数据库运维手册" in core and "钱工" in core and "澜川商业银行股份有限公司" in app,
          "LO: rtf \\info（title/author/company）被识别")
    check("2024-05-20T09:30:00" in core, "LO: rtf \\creatim 被识别")
    # VSDX
    pdf = soffice(o / "机房拓扑.vsdx", "pdf", work)
    t = squash(pdftext(pdf)) if pdf.exists() else ""
    check(pdf.exists() and "core-sw-01" in t and st.VSDX_CORE_IP in t and "核心区" in t and "互联网出口" in t,
          "LO: vsdx→pdf 含形状中文与 IP")
    check("10G" in t and "100M" in t, "LO: vsdx 连线文字可见")
    png = soffice(o / "机房拓扑.vsdx", "png", work)
    NOTES.append("INFO vsdx 渲染图：%s" % png)


def extra_cases(work: Path):
    """样本之外的参数组合：ODF 1.3、OFD 显式分页、vsdx 多页。"""
    work.mkdir(parents=True, exist_ok=True)
    o13 = other.make_odt(["ODF 1.3 文档", {"type": "table", "rows": [["a", "b"]], "header": False}],
                         odf_version="1.3", title="一点三")
    odf_structure("odt-1.3", o13.data, odf.MIME_ODT)
    s13 = other.make_ods([{"name": "S", "rows": [[1, 2.5, True, None, "x"]]}], odf_version="1.3")
    odf_structure("ods-1.3", s13.data, odf.MIME_ODS)
    p13 = other.make_odp([{"title": "T"}], odf_version="1.3")
    odf_structure("odp-1.3", p13.data, odf.MIME_ODP)
    f = other.make_ofd(pages=[["第一页"], ["第二页", {"text": "加粗行", "bold": True}], ["第三页"]], title="三页",
                       author="甲", page_numbers=False, marker=True)
    t = ofd_check("ofd-pages", f.data)
    check(f.meta["page_count"] == 3 and "加粗行" in t and TEST_MARKER in t, "ofd: 显式分页 3 页")
    long_ip = "说明" * 40 + "10.123.234.111" + "尾" * 40
    f2 = other.make_ofd(paragraphs=[long_ip], title="折行", author="甲")
    t2 = ofd_check("ofd-wrap", f2.data)
    check("10.123.234.111" in t2.split("\n") or any("10.123.234.111" in l for l in t2.split("\n")),
          "ofd: 折行不拆开 ASCII 词（IP）")
    v = other.make_vsdx(pages=[{"name": "一层", "nodes": [{"id": "a", "label": "甲"}, {"id": "b", "label": "乙"}],
                                "edges": [{"source": "a", "target": "b"}]},
                               {"name": "二层", "nodes": [{"id": "c", "label": "丙机房", "shape": "ellipse"}]}],
                        title="两页")
    vsdx_check("vsdx-2p", v.data)
    out = {"odt13.odt": o13, "ods13.ods": s13, "odp13.odp": p13, "two.vsdx": v}
    for n, art in out.items():
        (work / n).write_bytes(art.data)
    if shutil.which("soffice") and shutil.which("pdftotext"):
        for n in out:
            pdf = soffice(work / n, "pdf", work)
            check(pdf.exists(), "LO: %s→pdf 转换成功" % n)
        check("ODF1.3文档" in squash(pdftext(work / "odt13.pdf")), "LO: ODF 1.3 odt 正文可读")
        tv = squash(pdftext(work / "two.pdf"))
        check(pdfpages(work / "two.pdf") == 2 and "丙机房" in tv and "甲" in tv, "LO: vsdx 两页都导入")


# ---------------------------------------------------------------------------

def gen(dirname: Path):
    if dirname.exists():
        shutil.rmtree(dirname)
    mb = ManifestBuilder(dirname, industry="finance-bank")
    st.run(mb, random.Random(20240520))
    mb.write()
    return mb


def main(argv=None):
    argv = argv if argv is not None else sys.argv[1:]
    base = Path(argv[0]) if argv else Path(tempfile.gettempdir()) / "fmtkit_other_check"
    base.mkdir(parents=True, exist_ok=True)
    a, b = base / "run1", base / "run2"
    mb = gen(a)
    gen(b)
    files = sorted(p.relative_to(a) for p in a.rglob("*") if p.is_file())
    same = all((a / f).read_bytes() == (b / f).read_bytes() for f in files)
    check(same and files == sorted(p.relative_to(b) for p in b.rglob("*") if p.is_file()),
          "确定性：两次生成 %d 个文件逐字节一致" % len(files))

    # 再调用一次 run 拿到 Artifact（ManifestBuilder 只存文件），用于 texts 核对
    class _Cap:
        def __init__(self):
            self.items = {}

        def add(self, rel, art, **kw):
            self.items[rel] = (art, kw)

    cap = _Cap()
    st.run(cap, random.Random(20240520))
    for rel, (art, kw) in cap.items.items():
        data = (a / rel).read_bytes()
        check(data == art.data, "%s: 与落盘文件一致" % rel)
        fmt = kw["format"]
        if fmt in ("odt", "ods", "odp"):
            mime = {"odt": odf.MIME_ODT, "ods": odf.MIME_ODS, "odp": odf.MIME_ODP}[fmt]
            odf_structure(rel, data, mime)
            text = odf_extract(data)
        elif fmt == "ofd":
            text = ofd_check(rel, data)
        elif fmt == "vsdx":
            text = vsdx_check(rel, data)
        elif fmt == "drawio":
            text = drawio_check(rel, data)
        elif fmt == "rtf":
            p = rtf_check(rel, data)
            text = "\n".join(v for k, v in p.items())
            check(st.RTF_HIDDEN_PASSWORD in p["_hidden"] and "13700137000" in p["_hidden"],
                  "%s: 自写解析器识别出隐藏文字（\\v）" % rel)
            check("隐藏口令请在下次修订时删除" in p.get("annotation", "") and "钱工" in p.get("atnauthor", ""),
                  "%s: 自写解析器还原批注与作者" % rel)
            check("yr=2024;mo=5;dy=20;hr=9;min=30;" in p.get("creatim", ""), "%s: \\creatim 字段" % rel)
            body_lines = [l for l in p["body"].split("\n")]
            check("数据库运维手册" in body_lines and "监控平台\tops\t%s\t" % st.RTF_TABLE_PASSWORD in body_lines,
                  "%s: \\u 转义还原后的标题与表格行与输入一致" % rel)
        elif fmt == "sqlite":
            tabs, text = sqlite_check(rel, data)
            check("test_sample_marker" in tabs and "members" in tabs and "sys_config" in tabs,
                  "%s: 表齐全 %s" % (rel, tabs))
        else:
            text = data.decode("utf-8", "replace")
        missing = [t for t in art.texts for line in str(t).split("\n") if line.strip() and line not in text]
        check(not missing, "%s: Artifact.texts 全部可被独立抽取（%d 项）%s" % (rel, len(art.texts), missing[:3]))
        pv = [pp["value"] for pp in kw["planted"]]
        check(all(v in text for v in pv) and all(any(v in t for t in art.texts) for v in pv),
              "%s: planted 值可抽取 %s" % (rel, pv))
        check(TEST_MARKER in text, "%s: 含测试标记" % rel)

    # drawio：压缩写法往返 + 确定 id
    pages = [{"name": "P1", "nodes": [{"id": "a", "label": "主机A\n10.0.0.1", "props": {"ip": "10.0.0.1"}},
                                      {"id": "b", "label": "B & <C>"}],
              "edges": [{"source": "a", "target": "b", "label": "链路"}]}]
    u = other.make_drawio(pages=pages)
    c = other.make_drawio(pages=pages, compressed=True)
    ru = ET.fromstring(u.data)
    rc = ET.fromstring(c.data)
    plain = re.search(r"<diagram [^>]*>(.*)</diagram>", u.data.decode("utf-8"), re.S).group(1)
    check(ET.canonicalize(other.decode_drawio_diagram(rc.find("diagram").text)) == ET.canonicalize(plain),
          "drawio: 压缩写法解码后与明文 mxGraphModel 一致")
    check(TEST_MARKER.encode() in c.data, "drawio: 压缩文件仍含明文测试标记注释")
    t = drawio_check("drawio-esc", u.data)
    check("B & <C>" in t, "drawio: HTML 标签内特殊字符往返")

    sqlite_roundtrip()

    # RTF：任意文本（含 BMP 以外字符、> 32767 的码元）往返
    sample = "汉字ABC{}\\ 😀 \U00020000 ﹏ 中文"
    r = other.make_rtf([sample], marker=False, info=False)
    p = rtf_parse(r.data)
    check(sample in p["body"], "rtf: 任意文本 \\uN? 往返（含代理对与负数码元）")

    extra_cases(base / "extra")
    lo_checks(a, base / "lo")

    print("\n".join(NOTES))
    print("-" * 60)
    if FAILS:
        print("\n".join(FAILS))
        print("共 %d 项失败" % len(FAILS))
        return 1
    print("全部通过（%d 项）" % len([n for n in NOTES if n.startswith("OK")]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
