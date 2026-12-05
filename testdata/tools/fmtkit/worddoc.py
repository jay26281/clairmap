"""Word 97-2003 二进制文档（.doc，[MS-DOC]，nFib 0x00C1）最小写入器与独立读取器。

只覆盖"纯文本段落"文档，但包含 Word 读取所需的全部基本结构：
    Root Entry（CLSID {00020906-0000-0000-C000-000000000046}）
    ├── WordDocument    FIB（FibBase wIdent 0xA5EC / nFib 0x00C1 / fWhichTblStm=1 / fExtChar=1，
    │                   FibRgW97、FibRgLw97（cbMac、ccpText）、FibRgFcLcb97（93 对））
    │                   + Unicode 正文（0x0400 起，UTF-16LE，段落以 \\r 结束）
    │                   + Sepx（A4 纸张与页边距）+ CHPX FKP 页 + PAPX FKP 页（512 字节对齐）
    ├── 1Table          Stsh（Normal / Default Paragraph Font，15 个固定槽位）、PlcfSed、PlcBteChpx、
    │                   PlcBtePapx、SttbfFfn（Times New Roman / 宋体 / Arial）、Dop97（500 字节）、
    │                   Clx（Pcdt/PlcPcd：单个片段指向 Unicode 正文，fc 不设压缩位）
    ├── \\x05SummaryInformation / \\x05DocumentSummaryInformation
    └── \\x01CompObj     "Microsoft Word 97-2003 Document" / MSWordDoc / Word.Document.8

限制：无表格、图片、页眉页脚、批注、字符级格式；所有段落使用 Normal 样式（五号 10.5 磅，中文字体宋体）。
本容器只能用 LibreOffice 验证；Microsoft Word 能否打开需在 Windows 上复测。
"""
from __future__ import annotations

import datetime as _dt
import struct
from typing import List, Optional, Sequence

from .cfb import CfbReader, CfbWriter, document_summary_information, summary_information
from .common import Artifact, DEFAULT_DT, save, TEST_MARKER, TEST_MARKER_LINE

__all__ = ["word_doc", "read_doc", "CLSID_WORD_DOC8"]

CLSID_WORD_DOC8 = "{00020906-0000-0000-C000-000000000046}"
TEXT_START = 0x0400


def _ffn(name: str, ff: int, chs: int, ttf: bool = True) -> bytes:
    nm = name.encode("utf-16-le") + b"\x00\x00"
    body = struct.pack("<BHBB", (2 | (4 if ttf else 0) | (ff << 4)), 400, chs, 0) + b"\x00" * 10 + b"\x00" * 24 + nm
    return bytes([len(body)]) + body  # cbFfnM1 = 总长 - 1


def _sttbf_ffn() -> bytes:
    fonts = [_ffn("Times New Roman", 1, 0), _ffn("宋体", 0, 0x86), _ffn("Arial", 2, 0)]
    return struct.pack("<HH", len(fonts), 0) + b"".join(fonts)


def _lpupx(grpprl: bytes) -> bytes:
    b = struct.pack("<H", len(grpprl)) + grpprl
    return b + (b"\x00" if len(grpprl) % 2 else b"")


def _std(sti: int, stk: int, istd_base: int, istd_next: int, name: str, upxs: List[bytes]) -> bytes:
    nm = struct.pack("<H", len(name)) + name.encode("utf-16-le") + b"\x00\x00"
    tail = nm + b"".join(upxs)
    cb = 10 + len(tail)
    base = struct.pack("<HHHHH", sti & 0x0FFF, (stk & 0xF) | (istd_base << 4), (len(upxs) & 0xF) | (istd_next << 4), cb, 0)
    return struct.pack("<H", cb) + base + tail


def _stsh() -> bytes:
    stshi = struct.pack("<HHHHHHHHH", 15, 0x000A, 0x0001, 0x005B, 0x000F, 0, 0, 1, 0)
    chp = (struct.pack("<HH", 0x4A4F, 0) + struct.pack("<HH", 0x4A50, 1) + struct.pack("<HH", 0x4A51, 0)
           + struct.pack("<HH", 0x4A43, 21) + struct.pack("<HH", 0x486D, 0x0409) + struct.pack("<HH", 0x486E, 0x0804))
    normal = _std(0, 1, 0x0FFF, 0, "Normal", [_lpupx(struct.pack("<H", 0)), _lpupx(chp)])
    dpf = _std(65, 2, 0x0FFF, 10, "Default Paragraph Font", [_lpupx(b"")])
    out = struct.pack("<H", len(stshi)) + stshi + normal
    for _ in range(1, 10):
        out += struct.pack("<H", 0)
    out += dpf
    for _ in range(11, 15):
        out += struct.pack("<H", 0)
    return out


def _dop(created: _dt.datetime, nwords: int, nchars: int, nparas: int) -> bytes:
    def dttm(d: _dt.datetime) -> int:
        wdy = (d.weekday() + 1) % 7
        return (d.minute & 0x3F) | ((d.hour & 0x1F) << 6) | ((d.day & 0x1F) << 11) | ((d.month & 0xF) << 16) \
            | (((d.year - 1900) & 0x1FF) << 20) | ((wdy & 7) << 29)
    dop = bytearray(500)
    struct.pack_into("<H", dop, 0, 0x0002)            # fWidowControl
    struct.pack_into("<H", dop, 2, 1 << 2)            # nFtn = 1
    struct.pack_into("<H", dop, 10, 720)              # dxaTab 0.5 英寸
    struct.pack_into("<H", dop, 14, 360)              # dxaHotZ
    struct.pack_into("<II", dop, 20, dttm(created), dttm(created))   # dttmCreated / dttmRevised
    struct.pack_into("<H", dop, 32, 1)                # nRevision
    struct.pack_into("<IIHI", dop, 38, nwords, nchars, 1, nparas)    # cWords cCh cPg cParas
    struct.pack_into("<H", dop, 52, 1 << 2)           # nEdn = 1
    return bytes(dop)


def _chpx_fkp(fc_start: int, fc_end: int) -> bytes:
    page = bytearray(512)
    struct.pack_into("<II", page, 0, fc_start, fc_end)
    page[8] = 0          # rgb[0] = 0：无直接格式，继承样式
    page[511] = 1        # crun
    return bytes(page)


def _papx_fkps(para_fcs: List[int]) -> List[tuple]:
    """para_fcs：段落起点 fc 列表 + 结尾 fc。返回 [(首 fc, 页字节)]。"""
    pages = []
    n = len(para_fcs) - 1
    i = 0
    while i < n:
        cnt = min(29, n - i)
        page = bytearray(512)
        fcs = para_fcs[i:i + cnt + 1]
        struct.pack_into("<%dI" % len(fcs), page, 0, *fcs)
        off = 4 * len(fcs)
        for k in range(cnt):
            page[off + 13 * k] = 506 // 2   # BxPap.bOffset → PapxInFkp
        page[506:510] = b"\x00\x01\x00\x00"  # cb=0, cb'=1, istd=0（Normal）
        page[511] = cnt
        pages.append((fcs[0], bytes(page)))
        i += cnt
    return pages


def _compobj() -> bytes:
    def lpa(s: str) -> bytes:
        b = s.encode("ascii") + b"\x00"
        return struct.pack("<I", len(b)) + b
    hdr = struct.pack("<IIi", 0xFFFE0001, 0x00000A03, -1) + bytes.fromhex("0609020000000000C000000000000046")
    return hdr + lpa("Microsoft Word 97-2003 Document") + lpa("MSWordDoc") + lpa("Word.Document.8") \
        + struct.pack("<IIII", 0x71B239F4, 0, 0, 0)


def word_doc(*, paragraphs: Sequence[str], title: str = "", subject: str = "", author: str = "",
             company: str = "", keywords: str = "", comments: str = "", dt: Optional[_dt.datetime] = None,
             add_marker: bool = True, path=None) -> Artifact:
    """生成最小 Word 97-2003 .doc。

    paragraphs  段落文本列表（段内 "\\n" 写成手动换行 0x0B；不允许其他控制字符）
    title/subject/author/keywords/comments  SummaryInformation；company  DocumentSummaryInformation
    dt          创建/修改时间（属性集与 Dop），默认 DEFAULT_DT
    add_marker  没有段落含 TEST SAMPLE - FICTIONAL DATA 时末尾追加测试标记段
    path        可选写盘路径
    返回 Artifact(ext="doc")；texts 为段落文本与属性
    """
    dt = dt or DEFAULT_DT
    paras = [str(p) for p in paragraphs] or [""]
    if add_marker and not any(TEST_MARKER in p for p in paras):
        paras.append(TEST_MARKER_LINE)
    clean = []
    for p in paras:
        p = p.replace("\r\n", "\n").replace("\r", "\n").replace("\n", "\x0b").replace("\t", "\t")
        p = "".join(c for c in p if c in "\t\x0b" or ord(c) >= 0x20)
        clean.append(p)
    text = "\r".join(clean) + "\r"
    tb = text.encode("utf-16-le")
    ccp = len(tb) // 2

    wd = bytearray(TEXT_START)          # FIB 占位，正文从 0x400 开始
    fc_text = len(wd)
    wd += tb
    if len(wd) % 2:
        wd += b"\x00"
    sepx_grpprl = (struct.pack("<HH", 0xB01F, 11906) + struct.pack("<HH", 0xB020, 16838)
                   + struct.pack("<HH", 0xB021, 1800) + struct.pack("<HH", 0xB022, 1800)
                   + struct.pack("<Hh", 0x9023, 1440) + struct.pack("<Hh", 0x9024, 1440))
    fc_sepx = len(wd)
    wd += struct.pack("<H", len(sepx_grpprl)) + sepx_grpprl
    wd += b"\x00" * ((-len(wd)) % 512)
    fc_end = fc_text + len(tb)
    chpx_pn = len(wd) // 512
    wd += _chpx_fkp(fc_text, fc_end)
    para_fcs = [fc_text]
    pos = fc_text
    for p in clean:
        pos += 2 * (len(p.encode("utf-16-le")) // 2 + 1)
        para_fcs.append(pos)
    assert para_fcs[-1] == fc_end
    papx = []
    for first_fc, page in _papx_fkps(para_fcs):
        papx.append((first_fc, len(wd) // 512))
        wd += page

    # ---- 1Table ----
    tbl = bytearray()
    fclcb = [(0, 0)] * 93

    def put(idx: int, data: bytes) -> None:
        nonlocal tbl
        fclcb[idx] = (len(tbl), len(data))
        tbl += data
        if len(tbl) % 2:
            tbl += b"\x00"

    stsh = _stsh()
    fclcb[0] = (0, len(stsh))   # fcStshfOrig = fcStshf
    put(1, stsh)
    put(6, struct.pack("<II", 0, ccp) + struct.pack("<HIHI", 0, fc_sepx, 0, 0xFFFFFFFF))    # PlcfSed
    put(12, struct.pack("<II", fc_text, fc_end) + struct.pack("<I", chpx_pn))               # PlcBteChpx
    put(13, b"".join(struct.pack("<I", f) for f, _ in papx) + struct.pack("<I", fc_end)
        + b"".join(struct.pack("<I", pn) for _, pn in papx))                                # PlcBtePapx
    put(15, _sttbf_ffn())                                                                    # SttbfFfn
    nwords = sum(len(p.split()) for p in clean)
    put(31, _dop(dt, nwords, ccp, len(clean)))                                              # Dop97
    plcpcd = struct.pack("<II", 0, ccp) + struct.pack("<HIH", 0, fc_text & 0x3FFFFFFF, 0)   # 单片段，Unicode
    put(33, b"\x02" + struct.pack("<I", len(plcpcd)) + plcpcd)                              # Clx/Pcdt

    # ---- FIB ----
    fib = bytearray()
    fib += struct.pack("<HHHHHH", 0xA5EC, 0x00C1, 0, 0x0804, 0, 0x0200 | 0x1000)
    fib += struct.pack("<HIBBHHII", 0x00BF, 0, 0, 0, 0, 0, 0, 0)
    assert len(fib) == 32
    fib += struct.pack("<H", 14) + b"\x00" * 26 + struct.pack("<H", 0x0804)   # csw + FibRgW97（lidFE）
    lw = [0] * 22
    lw[0] = len(wd)        # cbMac
    lw[3] = ccp            # ccpText
    fib += struct.pack("<H", 22) + struct.pack("<22i", *lw)
    fib += struct.pack("<H", 93) + b"".join(struct.pack("<II", fc, lcb) for fc, lcb in fclcb)
    fib += struct.pack("<H", 0)   # cswNew = 0（nFib 0x00C1）
    assert len(fib) <= TEXT_START
    wd[0:len(fib)] = fib

    w = CfbWriter(root_clsid=CLSID_WORD_DOC8)
    w.add_stream("WordDocument", bytes(wd))
    w.add_stream("1Table", bytes(tbl))
    w.add_stream("\x05SummaryInformation", summary_information(
        title=title, subject=subject, author=author, keywords=keywords, comments=comments,
        app_name="Microsoft Office Word", created=dt, modified=dt))
    w.add_stream("\x05DocumentSummaryInformation", document_summary_information(company=company))
    w.add_stream("\x01CompObj", _compobj())
    texts = [p for p in paras if p] + [t for t in (title, subject, author, company, keywords, comments) if t]
    art = Artifact(data=w.to_bytes(), texts=texts, ext="doc", meta={"ccpText": ccp, "paragraphs": len(clean)})
    save(art, path)
    return art


# ===========================================================================
# 独立读取
# ===========================================================================

def read_doc(data: bytes) -> dict:
    """独立解析 .doc：按 FIB → 表流 → Clx 片段表还原正文，并核对 PlcBteChpx/Papx 覆盖范围。"""
    r = CfbReader(data)
    wd = r.open("WordDocument")
    ident, nfib, _u, lid, _pn, flags = struct.unpack_from("<HHHHHH", wd, 0)
    if ident != 0xA5EC:
        raise ValueError("wIdent 不是 0xA5EC")
    table = r.open("1Table" if flags & 0x0200 else "0Table")
    p = 32
    csw = struct.unpack_from("<H", wd, p)[0]
    p += 2 + 2 * csw
    cslw = struct.unpack_from("<H", wd, p)[0]
    lw = struct.unpack_from("<%di" % cslw, wd, p + 2)
    p += 2 + 4 * cslw
    cb = struct.unpack_from("<H", wd, p)[0]
    pairs = [struct.unpack_from("<II", wd, p + 2 + 8 * i) for i in range(cb)]
    cbmac, ccp = lw[0], lw[3]
    if cbmac > len(wd):
        raise ValueError("cbMac 超过 WordDocument 流长度")
    fc, lcb = pairs[33]
    clx = table[fc:fc + lcb]
    q = 0
    while clx[q] == 0x01:
        q += 3 + struct.unpack_from("<H", clx, q + 1)[0]
    if clx[q] != 0x02:
        raise ValueError("Clx 中缺少 Pcdt")
    lcbp = struct.unpack_from("<I", clx, q + 1)[0]
    plc = clx[q + 5:q + 5 + lcbp]
    n = (lcbp - 4) // 12
    cps = struct.unpack_from("<%dI" % (n + 1), plc, 0)
    text = []
    for i in range(n):
        _f, fcc, _prm = struct.unpack_from("<HIH", plc, 4 * (n + 1) + 8 * i)
        cnt = cps[i + 1] - cps[i]
        if fcc & 0x40000000:
            off = (fcc & 0x3FFFFFFF) // 2
            text.append(wd[off:off + cnt].decode("cp1252", "replace"))
        else:
            off = fcc & 0x3FFFFFFF
            text.append(wd[off:off + 2 * cnt].decode("utf-16-le"))
    full = "".join(text)
    if cps[-1] != ccp:
        raise ValueError("片段表末 CP 与 ccpText 不符")
    # PlcBteChpx / Papx 覆盖检查
    for idx, what in ((12, "Chpx"), (13, "Papx")):
        f2, l2 = pairs[idx]
        k = (l2 - 4) // 8
        fcs = struct.unpack_from("<%dI" % (k + 1), table, f2)
        pns = struct.unpack_from("<%dI" % k, table, f2 + 4 * (k + 1))
        for j, pn in enumerate(pns):
            page = wd[pn * 512:(pn + 1) * 512]
            cnt = page[511]
            first = struct.unpack_from("<I", page, 0)[0]
            last = struct.unpack_from("<I", page, 4 * cnt)[0]
            if first != fcs[j] or last != fcs[j + 1]:
                raise ValueError("PlcBte%s 与 FKP 页的 fc 范围不一致" % what)
    props = {}
    from .cfb import read_property_set
    for sn in ("\x05SummaryInformation", "\x05DocumentSummaryInformation"):
        if r.exists(sn):
            props.update(read_property_set(r.open(sn)))
    return {"nfib": nfib, "lid": lid, "ccpText": ccp, "text": full, "props": props,
            "fonts_bytes": pairs[15][1], "stsh_bytes": pairs[1][1], "dop_bytes": pairs[31][1]}
