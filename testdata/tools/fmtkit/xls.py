"""Excel 97-2003 二进制工作簿（BIFF8，.xls）写入器；同一写入器输出 WPS 表格 .et（结构与 xls 相同）。

文件结构（CFB 容器，见 fmtkit.cfb）：
    Root Entry（CLSID {00020820-0000-0000-C000-000000000046}）
    ├── Workbook                       BIFF8 记录流
    ├── \\x05SummaryInformation         标题、主题、作者、关键词、备注、最后保存者、应用名、时间（[MS-OLEPS]）
    ├── \\x05DocumentSummaryInformation 公司、经理、类别
    └── \\x01CompObj                    OLE 类型信息（Biff8 / Excel.Sheet.8）

Workbook 流：
    全局子流  BOF(0x0809, vers 0x0600, dt 0x0005)、INTERFACEHDR、MMS、INTERFACEEND、WRITEACCESS、CODEPAGE(1200)、
              DSF、TABID、FNGROUPCOUNT、WINDOWPROTECT/PROTECT/PASSWORD/PROT4REV/PROT4REVPASS、WINDOW1、BACKUP、
              HIDEOBJ、DATEMODE、PRECISION、REFRESHALL、BOOKBOOL、FONT×5（索引 4 按规范跳过）、FORMAT、
              XF（15 个 style XF + 1 个默认 cell XF + 5 个内置样式 XF + 自定义 cell XF）、STYLE、USESELFS、
              BOUNDSHEET8（lbPlyPos 写完后回填；hsState 0 visible / 1 hidden / 2 veryHidden）、COUNTRY、
              SST（超过 8224 字节自动拆分 CONTINUE，字符串跨 CONTINUE 时在续记录开头重写 grbit 字节）、EXTSST、EOF
    工作表子流 BOF(dt 0x0010)、INDEX、计算/打印相关记录、[HEADER]/[FOOTER]、DEFCOLWIDTH、COLINFO、DIMENSIONS、
              每 32 行一个行块（ROW… 单元格… DBCELL）、WINDOW2、MERGEDCELLS、EOF
    单元格：字符串 LABELSST、整数 RK（30 位范围内）、其他数字 NUMBER、布尔 BOOLERR、日期 NUMBER+日期 XF、
            合并区域内的空格 BLANK。
"""
from __future__ import annotations

import datetime as _dt
import struct
from typing import Dict, List, Optional, Sequence, Tuple, Union

from .cfb import CfbReader, CfbWriter, document_summary_information, summary_information
from .common import Artifact, DEFAULT_DT, save, TEST_MARKER, TEST_MARKER_LINE

__all__ = ["xls_workbook", "et_workbook", "read_xls", "CLSID_EXCEL_SHEET8", "MAX_RECORD_DATA"]

CLSID_EXCEL_SHEET8 = "{00020820-0000-0000-C000-000000000046}"
MAX_RECORD_DATA = 8224

R_EOF, R_BOF, R_CONTINUE = 0x000A, 0x0809, 0x003C
R_SST, R_EXTSST, R_LABELSST, R_NUMBER, R_RK, R_BOOLERR, R_BLANK = 0x00FC, 0x00FF, 0x00FD, 0x0203, 0x027E, 0x0205, 0x0201
R_BOUNDSHEET, R_ROW, R_DBCELL, R_INDEX, R_DIMENSIONS, R_WINDOW2, R_MERGEDCELLS = 0x0085, 0x0208, 0x00D7, 0x020B, 0x0200, 0x023E, 0x00E5
R_DEFCOLWIDTH, R_COLINFO, R_HEADER, R_FOOTER = 0x0055, 0x007D, 0x0014, 0x0015

STATE = {"visible": 0, "hidden": 1, "veryhidden": 2, "very_hidden": 2, 0: 0, 1: 1, 2: 2}

# 自定义 cell XF 索引
XF_DEFAULT, XF_BOLD, XF_DATE, XF_DATETIME, XF_WRAP, XF_TITLE = 15, 21, 22, 23, 24, 25

CellT = Union[None, str, int, float, bool, _dt.date, _dt.datetime]


def _rec(rtype: int, data: bytes = b"") -> bytes:
    if len(data) > MAX_RECORD_DATA:
        raise ValueError("BIFF 记录 0x%04X 超过 8224 字节" % rtype)
    return struct.pack("<HH", rtype, len(data)) + data


def _is_compressible(s: str) -> bool:
    return all(ord(c) < 256 for c in s)


def _xl_unicode(s: str, cch_bytes: int = 2) -> bytes:
    """XLUnicodeString（cch 2 字节）或 ShortXLUnicodeString（cch 1 字节）。"""
    if _is_compressible(s):
        body, hb = s.encode("latin-1"), 0
    else:
        body, hb = s.encode("utf-16-le"), 1
    n = len(s.encode("utf-16-le")) // 2
    return (struct.pack("<B", n) if cch_bytes == 1 else struct.pack("<H", n)) + bytes([hb]) + body


def _font(name: str, height: int = 220, bold: bool = False, charset: int = 0x86) -> bytes:
    data = struct.pack("<HHHHHBBBB", height, 0x0000, 0x7FFF, 700 if bold else 400, 0, 0, 0x02, charset, 0)
    return _rec(0x0031, data + _xl_unicode(name, 1))


def _xf(ifnt: int, ifmt: int, style: bool, parent: int = 0, align: int = 0x20, used: int = 0) -> bytes:
    if style:
        prot = 0x0001 | 0x0004 | (0xFFF << 4)          # fLocked | fStyle | ixfParent=0xFFF
    else:
        prot = 0x0001 | ((parent & 0xFFF) << 4)
    data = struct.pack("<HHHBBBB", ifnt, ifmt, prot, align, 0, 0, used)
    data += struct.pack("<IIH", 0, 0, 0x40 | (0x41 << 7))
    assert len(data) == 20
    return _rec(0x00E0, data)


def _excel_serial(v: Union[_dt.date, _dt.datetime]) -> float:
    base = _dt.datetime(1899, 12, 30)
    if not isinstance(v, _dt.datetime):
        v = _dt.datetime(v.year, v.month, v.day)
    d = v.replace(tzinfo=None) - base
    return d.days + d.seconds / 86400.0 + d.microseconds / 86400e6


def _rk(v: Union[int, float]) -> Optional[int]:
    """能精确表示为 RK（整数，fX100=0，fInt=1）时返回 RK 值。"""
    if isinstance(v, bool):
        return None
    if isinstance(v, int) or (isinstance(v, float) and v.is_integer()):
        iv = int(v)
        if -(1 << 29) <= iv < (1 << 29):
            return ((iv << 2) | 0x2) & 0xFFFFFFFF
    return None


class _SST:
    def __init__(self):
        self.index: Dict[str, int] = {}
        self.strings: List[str] = []
        self.total = 0

    def add(self, s: str) -> int:
        self.total += 1
        if s not in self.index:
            self.index[s] = len(self.strings)
            self.strings.append(s)
        return self.index[s]

    def records(self, abs_pos: int) -> Tuple[bytes, bytes]:
        """返回 (SST+CONTINUE 记录串, EXTSST 记录)。abs_pos = SST 记录在 Workbook 流中的起始偏移。"""
        recs: List[bytearray] = [bytearray(struct.pack("<II", self.total, len(self.strings)))]
        starts: List[Tuple[int, int]] = []  # (记录序号, 记录数据内偏移)
        for s in self.strings:
            hb = 0 if _is_compressible(s) else 1
            cs = 1 + hb
            raw = s.encode("latin-1") if hb == 0 else s.encode("utf-16-le")
            nch = len(raw) // cs
            head = struct.pack("<HB", nch, hb)
            cur = recs[-1]
            need_first = 3 + (cs if nch else 0)
            if len(cur) + need_first > MAX_RECORD_DATA:
                recs.append(bytearray())
                cur = recs[-1]
            starts.append((len(recs) - 1, len(cur)))
            cur += head
            pos = 0
            while True:
                room = (MAX_RECORD_DATA - len(cur)) // cs
                take = min(room, nch - pos)
                cur += raw[pos * cs:(pos + take) * cs]
                pos += take
                if pos >= nch:
                    break
                recs.append(bytearray([hb]))  # 续记录开头重写 grbit
                cur = recs[-1]
        out = bytearray()
        rec_pos = []
        p = abs_pos
        for i, r in enumerate(recs):
            rec_pos.append(p)
            out += _rec(R_SST if i == 0 else R_CONTINUE, bytes(r))
            p += 4 + len(r)
        n = len(self.strings)
        dsst = max(8, (n + 127) // 128)
        ext = bytearray(struct.pack("<H", dsst))
        for i in range(0, n, dsst):
            ri, off = starts[i]
            ib = rec_pos[ri] + 4 + off
            ext += struct.pack("<IHH", ib, off + 4, 0)
        return bytes(out), _rec(R_EXTSST, bytes(ext))


def _norm_sheet(sh: dict, i: int) -> dict:
    s = dict(sh)
    s.setdefault("name", "Sheet%d" % (i + 1))
    if len(s["name"]) > 31 or any(c in s["name"] for c in "[]:*?/\\"):
        raise ValueError("工作表名非法（≤31 字符，不含 []:*?/\\）: %r" % s["name"])
    st = s.get("state", "visible")
    s["state"] = STATE[st.lower() if isinstance(st, str) else st]
    s.setdefault("rows", [])
    s.setdefault("merges", [])
    return s


def _cell_records(r: int, c: int, v: CellT, xf: Optional[int], sst: _SST) -> bytes:
    if v is None:
        return b""
    if isinstance(v, bool):
        return _rec(R_BOOLERR, struct.pack("<HHHBB", r, c, xf or XF_DEFAULT, 1 if v else 0, 0))
    if isinstance(v, _dt.datetime):
        return _rec(R_NUMBER, struct.pack("<HHHd", r, c, xf or XF_DATETIME, _excel_serial(v)))
    if isinstance(v, _dt.date):
        return _rec(R_NUMBER, struct.pack("<HHHd", r, c, xf or XF_DATE, _excel_serial(v)))
    if isinstance(v, (int, float)):
        rk = _rk(v)
        if rk is not None:
            return _rec(R_RK, struct.pack("<HHHI", r, c, xf or XF_DEFAULT, rk))
        return _rec(R_NUMBER, struct.pack("<HHHd", r, c, xf or XF_DEFAULT, float(v)))
    s = str(v)
    if len(s) > 32767:
        raise ValueError("单元格字符串超过 32767 字符")
    if xf is None:
        xf = XF_WRAP if "\n" in s else XF_DEFAULT
    return _rec(R_LABELSST, struct.pack("<HHHI", r, c, xf, sst.add(s)))


def _sheet_stream(sh: dict, base: int, sst: _SST, selected: bool) -> bytes:
    rows: List[list] = [list(r) for r in sh["rows"]]
    bold_rows = set(sh.get("bold_rows", [0] if sh.get("bold_header") else []))
    styles: Dict[Tuple[int, int], int] = dict(sh.get("cell_xf", {}))
    hidden_rows = set(sh.get("hidden_rows", []))
    hidden_cols = set(sh.get("hidden_cols", []))
    col_widths: Dict[int, float] = dict(sh.get("col_widths", {}))
    merges = [tuple(m) for m in sh["merges"]]
    merged_blank: Dict[Tuple[int, int], int] = {}
    for (r1, c1, r2, c2) in merges:
        if r1 > r2 or c1 > c2:
            raise ValueError("合并区域坐标顺序错误")
        while len(rows) <= r2:
            rows.append([])
        for rr in range(r1, r2 + 1):
            while len(rows[rr]) <= c2:
                rows[rr].append(None)
        styles.setdefault((r1, c1), XF_TITLE)
        for rr in range(r1, r2 + 1):
            for cc in range(c1, c2 + 1):
                if (rr, cc) != (r1, c1):
                    merged_blank[(rr, cc)] = styles.get((r1, c1), XF_TITLE)
    if len(rows) > 65536 or any(len(r) > 256 for r in rows):
        raise ValueError("BIFF8 最多 65536 行 × 256 列")

    # 每行：单元格记录
    row_cells: Dict[int, Tuple[int, int, bytes]] = {}
    for ri, row in enumerate(rows):
        buf = bytearray()
        cmin, cmax = None, None
        for ci, v in enumerate(row):
            xf = styles.get((ri, ci))
            if xf is None and ri in bold_rows and isinstance(v, str):
                xf = XF_BOLD
            rec = _cell_records(ri, ci, v, xf, sst)
            if not rec and (ri, ci) in merged_blank:
                rec = _rec(R_BLANK, struct.pack("<HHH", ri, ci, merged_blank[(ri, ci)]))
            if rec:
                buf += rec
                cmin = ci if cmin is None else cmin
                cmax = ci
        if cmin is not None or ri in hidden_rows:
            row_cells[ri] = (cmin or 0, (cmax + 1) if cmax is not None else 0, bytes(buf))
    for ri in hidden_rows:
        row_cells.setdefault(ri, (0, 0, b""))
    used_rows = sorted(row_cells)
    data_rows = [r for r in used_rows if row_cells[r][1] > 0]
    rw_mic = data_rows[0] if data_rows else 0
    rw_mac = data_rows[-1] + 1 if data_rows else 0
    col_mic = min((row_cells[r][0] for r in data_rows), default=0)
    col_mac = max((row_cells[r][1] for r in data_rows), default=0)
    blocks: Dict[int, List[int]] = {}
    for r in used_rows:
        blocks.setdefault(r // 32, []).append(r)

    pre = bytearray()
    pre += _rec(R_BOF, struct.pack("<HHHHII", 0x0600, 0x0010, 0x0DBB, 0x07CC, 0, 0x06))
    index_pos = len(pre)
    index_len = 4 + 16 + 4 * len(blocks)
    pre += b"\x00" * index_len  # INDEX 占位
    pre += _rec(0x000D, struct.pack("<h", 1))        # CALCMODE automatic
    pre += _rec(0x000C, struct.pack("<H", 100))      # CALCCOUNT
    pre += _rec(0x000F, struct.pack("<H", 1))        # CALCREFMODE A1
    pre += _rec(0x0011, struct.pack("<H", 0))        # CALCITER
    pre += _rec(0x0010, struct.pack("<d", 0.001))    # CALCDELTA
    pre += _rec(0x005F, struct.pack("<H", 1))        # CALCSAVERECALC
    pre += _rec(0x002A, struct.pack("<H", 0))        # PRINTROWCOL
    pre += _rec(0x002B, struct.pack("<H", 0))        # PRINTGRID
    pre += _rec(0x0082, struct.pack("<H", 1))        # GRIDSET
    pre += _rec(0x0080, struct.pack("<HHHH", 0, 0, 0, 0))  # GUTS
    pre += _rec(0x0225, struct.pack("<HH", 0, 0x0118))     # DEFAULTROWHEIGHT 14pt
    pre += _rec(0x0081, struct.pack("<H", 0x04C1))         # WSBOOL
    if sh.get("header"):
        pre += _rec(R_HEADER, _xl_unicode(sh["header"]))
    if sh.get("footer"):
        pre += _rec(R_FOOTER, _xl_unicode(sh["footer"]))
    pre += _rec(0x0083, struct.pack("<H", 0))        # HCENTER
    pre += _rec(0x0084, struct.pack("<H", 0))        # VCENTER
    defcol_pos = len(pre)
    pre += _rec(R_DEFCOLWIDTH, struct.pack("<H", 8))
    cols = sorted(set(col_widths) | hidden_cols)
    for c in cols:
        w = int(round(col_widths.get(c, 8.43) * 256))
        flags = 0x0001 if c in hidden_cols else 0
        if c in col_widths:
            flags |= 0x0002  # fUserSet
        pre += _rec(R_COLINFO, struct.pack("<HHHHHH", c, c, min(w, 0xFFFF), XF_DEFAULT, flags, 0))
    pre += _rec(R_DIMENSIONS, struct.pack("<IIHHH", rw_mic, rw_mac, col_mic, col_mac, 0))

    body = bytearray(pre)
    dbcell_pos: List[int] = []
    for bk in sorted(blocks):
        rws = blocks[bk]
        first_row_pos = len(body)
        for r in rws:
            cmin, cmax, _ = row_cells[r]
            grbit = 0x0100 | (XF_DEFAULT << 16)
            height = 0x0118
            if r in hidden_rows:
                grbit |= 0x20 | 0x40   # fDyZero | fUnsynced
            body += _rec(R_ROW, struct.pack("<HHHHHHI", r, cmin, cmax, height, 0, 0, grbit))
        offs = []
        ref = first_row_pos + 20  # 第二个 ROW 记录的起点（只有一个 ROW 时即第一个 ROW 的末尾）
        for r in rws:
            p = len(body)
            offs.append(p - ref)
            ref = p
            body += row_cells[r][2]
        dpos = len(body)
        dbcell_pos.append(base + dpos)
        body += _rec(R_DBCELL, struct.pack("<I", dpos - first_row_pos) + struct.pack("<%dH" % len(offs), *offs))
    grbit = 0x00B6 | (0x0600 if selected else 0)
    body += _rec(R_WINDOW2, struct.pack("<HHHHHHHHH", grbit, 0, 0, 0x40, 0, 0, 0, 0, 0))
    for i in range(0, len(merges), 1026):
        part = merges[i:i + 1026]
        body += _rec(R_MERGEDCELLS, struct.pack("<H", len(part)) + b"".join(
            struct.pack("<HHHH", r1, r2, c1, c2) for (r1, c1, r2, c2) in part))
    body += _rec(R_EOF)
    idx = struct.pack("<IIII", 0, rw_mic, rw_mac, base + defcol_pos) + b"".join(struct.pack("<I", p) for p in dbcell_pos)
    body[index_pos:index_pos + index_len] = _rec(R_INDEX, idx)
    return bytes(body)


def _compobj(user_type: str, clip: str, progid: str) -> bytes:
    def lpa(s: str) -> bytes:
        b = s.encode("ascii") + b"\x00"
        return struct.pack("<I", len(b)) + b
    hdr = struct.pack("<IIi", 0xFFFE0001, 0x00000A03, -1) + bytes.fromhex("2008020000000000C000000000000046")
    return hdr + lpa(user_type) + lpa(clip) + lpa(progid) + struct.pack("<IIII", 0x71B239F4, 0, 0, 0)


def xls_workbook(*, sheets: Sequence[dict], title: str = "", subject: str = "", author: str = "",
                 company: str = "", manager: str = "", category: str = "", keywords: str = "",
                 comments: str = "", last_author: str = "", app_name: str = "Microsoft Excel",
                 font_name: str = "宋体", dt: Optional[_dt.datetime] = None, modified: Optional[_dt.datetime] = None,
                 ext: str = "xls", add_marker: bool = True, path=None) -> Artifact:
    """生成 BIFF8 .xls（或结构完全相同的 WPS .et）。

    sheets      工作表列表，每项 dict：
                  name         表名（≤31 字符）
                  rows         二维列表；单元格可为 None/str/int/float/bool/date/datetime
                  state        "visible" | "hidden" | "veryHidden"（BOUNDSHEET8.hsState 0/1/2）
                  merges       [(行1, 列1, 行2, 列2), ...]（0 起，含端点；左上角默认居中加粗）
                  bold_header  True 时第 0 行字符串加粗；或 bold_rows=[行号...]
                  col_widths   {列号: 字符宽度}
                  hidden_cols  [列号...]（COLINFO fHidden）
                  hidden_rows  [行号...]（ROW fDyZero）
                  header / footer  页眉页脚文字（&L/&C/&R 语法同 Excel）
                  cell_xf      {(行, 列): XF 索引} 高级用法
                至少要有一个可见表；第一个可见表为活动表。
    title/subject/author/keywords/comments/last_author/app_name  SummaryInformation 属性
    company/manager/category   DocumentSummaryInformation 属性
    font_name   默认字体名（FONT 记录，字符集 GB2312）
    dt          创建时间（SummaryInformation），modified 最后保存时间；默认 DEFAULT_DT
    ext         "xls" 或 "et"
    add_marker  没有任何单元格包含 TEST SAMPLE - FICTIONAL DATA 时，在第一个可见表数据下方空一行写入测试标记行；
                SummaryInformation 的备注也会带上标记
    path        可选写盘路径
    返回 Artifact；texts 含全部单元格字符串、表名、页眉页脚与文档属性；meta["sheets"] 记录表名与状态
    """
    dt = dt or DEFAULT_DT
    shs = [_norm_sheet(s, i) for i, s in enumerate(sheets)]
    if not shs:
        raise ValueError("至少需要一个工作表")
    visible = [i for i, s in enumerate(shs) if s["state"] == 0]
    if not visible:
        raise ValueError("至少需要一个可见工作表")
    names_upper = [s["name"].upper() for s in shs]
    if len(set(names_upper)) != len(names_upper):
        raise ValueError("工作表名重复（不区分大小写）")
    active = visible[0]
    texts: List[str] = []
    if add_marker:
        has = any(isinstance(v, str) and TEST_MARKER in v for s in shs for row in s["rows"] for v in row)
        if not has:
            s0 = shs[active]
            s0["rows"] = [list(r) for r in s0["rows"]] + [[], [TEST_MARKER_LINE]]
        if TEST_MARKER not in comments:
            comments = (comments + " " if comments else "") + TEST_MARKER
    for s in shs:
        texts.append(s["name"])
        for row in s["rows"]:
            for v in row:
                if isinstance(v, str) and v:
                    texts.append(v)
        for k in ("header", "footer"):
            if s.get(k):
                texts.append(s[k])

    sst = _SST()
    # ---- 全局子流（BOUNDSHEET 位置先占位，之后回填） ----
    def globals_stream(positions: List[int]) -> Tuple[bytes, List[int]]:
        g = bytearray()
        g += _rec(R_BOF, struct.pack("<HHHHII", 0x0600, 0x0005, 0x0DBB, 0x07CC, 0, 0x06))
        g += _rec(0x00E1, struct.pack("<H", 0x04B0))     # INTERFACEHDR
        g += _rec(0x00C1, struct.pack("<H", 0))          # MMS
        g += _rec(0x00E2)                                # INTERFACEEND
        user = (last_author or author or "TEST SAMPLE - FICTIONAL DATA")[:54]
        wa = _xl_unicode(user)
        g += _rec(0x005C, wa + b"\x20" * (112 - len(wa)))   # WRITEACCESS
        g += _rec(0x0042, struct.pack("<H", 1200))       # CODEPAGE
        g += _rec(0x0161, struct.pack("<H", 0))          # DSF
        g += _rec(0x013D, b"".join(struct.pack("<H", i + 1) for i in range(len(shs))))  # TABID
        g += _rec(0x009C, struct.pack("<H", 0x0E))       # FNGROUPCOUNT
        g += _rec(0x0019, struct.pack("<H", 0))          # WINDOWPROTECT
        g += _rec(0x0012, struct.pack("<H", 0))          # PROTECT
        g += _rec(0x0013, struct.pack("<H", 0))          # PASSWORD
        g += _rec(0x01AF, struct.pack("<H", 0))          # PROT4REV
        g += _rec(0x01BC, struct.pack("<H", 0))          # PROT4REVPASS
        g += _rec(0x003D, struct.pack("<hhHHHHHHH", 0x0168, 0x001E, 0x3A5C, 0x23BE, 0x0038, active, 0, 1, 0x0258))
        g += _rec(0x0040, struct.pack("<H", 0))          # BACKUP
        g += _rec(0x008D, struct.pack("<H", 0))          # HIDEOBJ
        g += _rec(0x0022, struct.pack("<H", 0))          # DATEMODE 1900
        g += _rec(0x000E, struct.pack("<H", 1))          # PRECISION
        g += _rec(0x01B7, struct.pack("<H", 0))          # REFRESHALL
        g += _rec(0x00DA, struct.pack("<H", 0))          # BOOKBOOL
        for _ in range(4):                               # 字体 0-3（索引 4 不存在）
            g += _font(font_name)
        g += _font(font_name, bold=True)                 # 字体 5：加粗
        fmts = [(5, '"$"#,##0_);\\("$"#,##0\\)'), (6, '"$"#,##0_);[Red]\\("$"#,##0\\)'),
                (7, '"$"#,##0.00_);\\("$"#,##0.00\\)'), (8, '"$"#,##0.00_);[Red]\\("$"#,##0.00\\)'),
                (42, '_("$"* #,##0_);_("$"* \\(#,##0\\);_("$"* "-"_);_(@_)'),
                (41, '_(* #,##0_);_(* \\(#,##0\\);_(* "-"_);_(@_)'),
                (44, '_("$"* #,##0.00_);_("$"* \\(#,##0.00\\);_("$"* "-"??_);_(@_)'),
                (43, '_(* #,##0.00_);_(* \\(#,##0.00\\);_(* "-"??_);_(@_)'),
                (164, "yyyy\\-mm\\-dd"), (165, "yyyy\\-mm\\-dd\\ hh:mm:ss")]
        for ifmt, s in fmts:
            g += _rec(0x041E, struct.pack("<H", ifmt) + _xl_unicode(s))
        # XF 0-14：style XF
        g += _xf(0, 0, True, used=0x00)
        for i in range(1, 15):
            g += _xf(1 if i in (1, 2) else (2 if i in (3, 4) else 0), 0, True, used=0xF4)
        g += _xf(0, 0, False, 0, used=0x00)              # XF 15：默认 cell XF
        for ifmt in (43, 41, 44, 42, 9):                 # XF 16-20：内置样式 Comma/Comma[0]/Currency/Currency[0]/Percent
            g += _xf(1, ifmt, True, used=0xF8)
        g += _xf(5, 0, False, 0, used=0x08)              # XF 21：加粗
        g += _xf(0, 164, False, 0, used=0x04)            # XF 22：日期
        g += _xf(0, 165, False, 0, used=0x04)            # XF 23：日期时间
        g += _xf(0, 0, False, 0, align=0x28, used=0x10)  # XF 24：自动换行
        g += _xf(5, 0, False, 0, align=0x12, used=0x18)  # XF 25：加粗居中（合并标题）
        for ixf, sty in ((16, 3), (17, 6), (18, 4), (19, 7), (0, 0), (20, 5)):
            g += _rec(0x0293, struct.pack("<HBB", 0x8000 | ixf, sty, 0xFF))
        g += _rec(0x0160, struct.pack("<H", 1))          # USESELFS
        bs_pos = []
        for i, s in enumerate(shs):
            bs_pos.append(len(g))
            g += _rec(R_BOUNDSHEET, struct.pack("<IBB", positions[i] if positions else 0, s["state"], 0)
                      + _xl_unicode(s["name"], 1))
        g += _rec(0x008C, struct.pack("<HH", 1, 86))     # COUNTRY
        sst_recs, ext = sst.records(len(g))
        g += sst_recs + ext
        g += _rec(R_EOF)
        return bytes(g), bs_pos

    # 先生成工作表（填充 SST），全局子流长度与工作表偏移无关
    tmp_sheets = [None] * len(shs)
    probe = _SST()
    for i, s in enumerate(shs):
        _sheet_stream(s, 0, probe, i == active)
    sst = probe
    g0, _ = globals_stream([])
    pos = len(g0)
    positions = []
    sst_final = _SST()
    for i, s in enumerate(shs):
        positions.append(pos)
        tmp_sheets[i] = _sheet_stream(s, pos, sst_final, i == active)
        pos += len(tmp_sheets[i])
    assert sst_final.strings == probe.strings and sst_final.total == probe.total
    sst = sst_final
    g1, _ = globals_stream(positions)
    assert len(g1) == len(g0)
    wb = g1 + b"".join(tmp_sheets)
    if len(wb) < 4096:
        wb += b"\x00" * (4096 - len(wb))  # 与 Excel/xlwt 一致：Workbook 流至少 4096 字节，放在常规扇区

    w = CfbWriter(root_clsid=CLSID_EXCEL_SHEET8)
    w.add_stream("Workbook", wb)
    w.add_stream("\x05SummaryInformation", summary_information(
        title=title, subject=subject, author=author, keywords=keywords, comments=comments,
        last_author=last_author or author, app_name=app_name, created=dt, modified=modified or dt))
    w.add_stream("\x05DocumentSummaryInformation", document_summary_information(
        company=company, manager=manager, category=category))
    if ext == "et":
        w.add_stream("\x01CompObj", _compobj("WPS Spreadsheets", "Biff8", "Excel.Sheet.8"))
    else:
        w.add_stream("\x01CompObj", _compobj("Microsoft Office Excel 2003 Worksheet", "Biff8", "Excel.Sheet.8"))
    for t in (title, subject, author, company, manager, category, keywords, comments, last_author):
        if t:
            texts.append(t)
    art = Artifact(data=w.to_bytes(), texts=texts, ext=ext,
                   meta={"sheets": [(s["name"], ["visible", "hidden", "veryHidden"][s["state"]]) for s in shs]})
    save(art, path)
    return art


def et_workbook(**kw) -> Artifact:
    """WPS 表格 .et：结构与 xls 完全相同（BIFF8 + CFB），只是扩展名与 CompObj 用户类型不同。参数同 xls_workbook。"""
    kw.setdefault("app_name", "WPS 表格")
    kw["ext"] = "et"
    return xls_workbook(**kw)


# ===========================================================================
# 独立读取（核验用）
# ===========================================================================

def _r_records(stream: bytes, start: int = 0):
    p = start
    while p + 4 <= len(stream):
        t, n = struct.unpack_from("<HH", stream, p)
        yield p, t, stream[p + 4:p + 4 + n]
        p += 4 + n
        if t == R_EOF:
            return


def _r_sst(datas: List[bytes]) -> List[str]:
    """解析 SST 及其 CONTINUE（处理跨记录字符串的 grbit 重写）。"""
    out: List[str] = []
    ri, p = 0, 8
    cur = datas[0]
    total, uniq = struct.unpack_from("<II", cur, 0)
    for _ in range(uniq):
        if p >= len(cur):
            ri += 1
            cur, p = datas[ri], 0
        nch, flags = struct.unpack_from("<HB", cur, p)
        p += 3
        rich = flags & 0x08
        extst = flags & 0x04
        crun = cbext = 0
        if rich:
            crun = struct.unpack_from("<H", cur, p)[0]
            p += 2
        if extst:
            cbext = struct.unpack_from("<I", cur, p)[0]
            p += 4
        hb = flags & 1
        chars = []
        got = 0
        while got < nch:
            if p >= len(cur):
                ri += 1
                cur, p = datas[ri], 0
                hb = cur[0] & 1
                p = 1
            cs = 2 if hb else 1
            take = min(nch - got, (len(cur) - p) // cs)
            seg = cur[p:p + take * cs]
            chars.append(seg.decode("utf-16-le") if hb else seg.decode("latin-1"))
            p += take * cs
            got += take
        skip = crun * 4 + cbext
        while skip:
            if p >= len(cur):
                ri += 1
                cur, p = datas[ri], 0
            k = min(skip, len(cur) - p)
            p += k
            skip -= k
        out.append("".join(chars))
    return out


def _r_ustr(b: bytes, p: int, cch_len: int = 2) -> Tuple[str, int]:
    if cch_len == 1:
        n = b[p]
        p += 1
    else:
        n = struct.unpack_from("<H", b, p)[0]
        p += 2
    hb = b[p] & 1
    p += 1
    if hb:
        return b[p:p + 2 * n].decode("utf-16-le"), p + 2 * n
    return b[p:p + n].decode("latin-1"), p + n


def read_xls(data: bytes) -> dict:
    """独立解析 xls/et：返回 {"sheets": [{"name","state","cells":{(r,c):值},"merges","hidden_rows","hidden_cols",
    "header","footer"}], "sst": [...], "summary": 属性集, "checks": [...]}；同时核验 BOUNDSHEET 偏移、INDEX/DBCELL。"""
    from .cfb import read_property_set
    r = CfbReader(data)
    wb = r.open("Workbook")
    checks: List[str] = []
    recs = list(_r_records(wb))
    if recs[0][1] != R_BOF or struct.unpack_from("<HH", recs[0][2])[0:2] != (0x0600, 0x0005):
        raise ValueError("全局子流 BOF 错误")
    sheets = []
    sst_datas: List[bytes] = []
    in_sst = False
    fonts = xfs = 0
    for pos, t, d in recs:
        if t == R_SST:
            sst_datas = [d]
            in_sst = True
            continue
        if t == R_CONTINUE and in_sst:
            sst_datas.append(d)
            continue
        in_sst = False
        if t == 0x0031:
            fonts += 1
        elif t == 0x00E0:
            xfs += 1
        elif t == R_BOUNDSHEET:
            off, st, typ = struct.unpack_from("<IBB", d)
            name, _ = _r_ustr(d, 6, 1)
            sheets.append({"name": name, "state": ["visible", "hidden", "veryHidden"][st & 3], "offset": off})
        elif t == 0x0042:
            cp = struct.unpack_from("<H", d)[0]
            if cp != 1200:
                checks.append("CODEPAGE 不是 1200")
    sst = _r_sst(sst_datas) if sst_datas else []
    checks.append("FONT=%d XF=%d SST=%d CONTINUE=%d" % (fonts, xfs, len(sst), max(0, len(sst_datas) - 1)))
    for sh in sheets:
        p = sh["offset"]
        t, n = struct.unpack_from("<HH", wb, p)
        vers, dt_ = struct.unpack_from("<HH", wb, p + 4)
        if t != R_BOF or dt_ != 0x0010:
            raise ValueError("BOUNDSHEET 偏移未指向工作表 BOF：%s" % sh["name"])
        cells: Dict[Tuple[int, int], object] = {}
        merges = []
        hidden_rows, hidden_cols = [], []
        dbcells = []
        index_db = None
        for rp, t, d in _r_records(wb, p):
            if t == R_INDEX:
                _, mic, mac, ibxf = struct.unpack_from("<IIII", d)
                index_db = [struct.unpack_from("<I", d, 16 + 4 * k)[0] for k in range((len(d) - 16) // 4)]
                if struct.unpack_from("<H", wb, ibxf)[0] != R_DEFCOLWIDTH:
                    raise ValueError("INDEX.ibXF 未指向 DEFCOLWIDTH")
            elif t == R_DBCELL:
                dbcells.append(rp)
                rtrw = struct.unpack_from("<I", d)[0]
                if struct.unpack_from("<H", wb, rp - rtrw)[0] != R_ROW:
                    raise ValueError("DBCELL.dbRtrw 未指向 ROW")
                first_row = rp - rtrw
                ref = first_row + 20
                for k in range((len(d) - 4) // 2):
                    o = struct.unpack_from("<H", d, 4 + 2 * k)[0]
                    ref += o
                    if ref < rp and struct.unpack_from("<H", wb, ref)[0] not in (
                            R_LABELSST, R_NUMBER, R_RK, R_BOOLERR, R_BLANK, R_DBCELL):
                        raise ValueError("DBCELL.rgdb 未指向单元格记录")
            elif t == R_ROW:
                rw, _c1, _c2, _h, _r1, _r2, g = struct.unpack_from("<HHHHHHI", d)
                if g & 0x20:
                    hidden_rows.append(rw)
            elif t == R_COLINFO:
                c1, c2, _w, _x, fl = struct.unpack_from("<HHHHH", d)
                if fl & 1:
                    hidden_cols += list(range(c1, c2 + 1))
            elif t == R_LABELSST:
                rr, cc, _x, isst = struct.unpack_from("<HHHI", d)
                cells[(rr, cc)] = sst[isst]
            elif t == R_NUMBER:
                rr, cc, _x, v = struct.unpack_from("<HHHd", d)
                cells[(rr, cc)] = v
            elif t == R_RK:
                rr, cc, _x, rk = struct.unpack_from("<HHHI", d)
                if rk & 2:
                    v = struct.unpack("<i", struct.pack("<I", rk))[0] >> 2
                else:
                    v = struct.unpack("<d", struct.pack("<Q", (rk & 0xFFFFFFFC) << 32))[0]
                if rk & 1:
                    v = v / 100
                cells[(rr, cc)] = v
            elif t == R_BOOLERR:
                rr, cc, _x, b, fe = struct.unpack_from("<HHHBB", d)
                cells[(rr, cc)] = bool(b) if not fe else ("#ERR", b)
            elif t == R_MERGEDCELLS:
                k = struct.unpack_from("<H", d)[0]
                for j in range(k):
                    r1, r2, c1, c2 = struct.unpack_from("<HHHH", d, 2 + 8 * j)
                    merges.append((r1, c1, r2, c2))
            elif t in (R_HEADER, R_FOOTER) and d:
                sh["header" if t == R_HEADER else "footer"] = _r_ustr(d, 0)[0]
        if index_db is not None and index_db != dbcells:
            raise ValueError("INDEX.rgibRw 与 DBCELL 位置不一致：%s" % sh["name"])
        sh.update(cells=cells, merges=merges, hidden_rows=hidden_rows, hidden_cols=hidden_cols)
    summary = {}
    for sn in ("\x05SummaryInformation", "\x05DocumentSummaryInformation"):
        if r.exists(sn):
            summary.update(read_property_set(r.open(sn)))
    return {"sheets": sheets, "sst": sst, "summary": summary, "checks": checks, "streams": r.list_streams()}
