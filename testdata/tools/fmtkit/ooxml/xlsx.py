"""xlsx / xlsm / xltx / xltm 写入器（SpreadsheetML，ECMA-376 第 1 部分 §18）。

只依赖标准库，输出确定（同参数两次运行字节一致）。

支持：
- 多工作表，状态 visible / hidden / veryHidden；激活表与 firstSheet 自动指向可见表；
- 共享字符串（count / uniqueCount 正确）或内联字符串；数字、日期 / 时间（序列号 + numFmt）、布尔、公式（<f> + 缓存值 <v>）；
- 合并单元格、隐藏行、隐藏列、列宽、行高、冻结窗格、工作表标签颜色；
- 批注：commentsN.xml + 旧式 VML（vmlDrawingN.vml，o:shapelayout / v:shapetype _x0000_t202 / x:ClientData ObjectType="Note"）；
- 超链接（外部 URL / UNC，作为工作表关系 TargetMode="External"）；
- 定义名称（全局与工作表级 localSheetId，可隐藏）；
- core / app（含 HeadingPairs 与 TitlesOfParts）/ custom 文档属性；
- styles.xml（numFmts / fonts / fills / borders / cellStyleXfs / cellXfs / cellStyles 完整）、theme1.xml；
- 宏启用版本（xlsm，application/vnd.ms-excel.sheet.macroEnabled.main+xml + xl/vbaProject.bin）；
- 大表流式拼接字符串（5000 行 × 10 列约 0.1～0.3 秒）。

快速示例::

    from fmtkit.ooxml.xlsx import XlsxBuilder, Cell
    b = XlsxBuilder()
    b.add_sheet("台账", [["姓名", "入职日期", "在职"], ["张三", datetime.date(2023, 1, 5), True]],
                col_widths={"A": 12, "B": 14}, comments={"A2": ("管理员", "测试批注")})
    b.add_sheet("口令", [["root", "Fake@2024"]], state="veryHidden")
    b.define_name("全部人员", "台账!$A$1:$C$2")
    b.properties(title="人员台账", creator="李四", company="澜川商业银行股份有限公司")
    art = b.build()               # Artifact，art.ext == "xlsx"
    art = b.build(macro=True)     # xlsm
"""
from __future__ import annotations

import datetime as _dt
import decimal as _decimal
import math
import re
from typing import Any, Iterable, Optional, Sequence, Union

from ..common import (Artifact, DEFAULT_DT, TEST_MARKER, XML_DECL, save,
                      w3cdtf)
from . import _opc

__all__ = [
    "XlsxBuilder", "XlsxSheet", "XlsxCell", "make_xlsx", "excel_serial", "serial_to_datetime",
    "col_letter", "col_index", "cell_ref", "parse_cell_ref", "quote_sheet_name", "sheet_ref",
    "XLSX_STYLE_PRESETS",
]

# ---------------------------------------------------------------------------
# 命名空间、关系类型、内容类型
# ---------------------------------------------------------------------------
NS_MAIN = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
NS_R = _opc.R_OFFICE
RT_WORKSHEET = _opc.R_OFFICE + "/worksheet"
RT_SHARED_STRINGS = _opc.R_OFFICE + "/sharedStrings"
RT_VML = _opc.R_OFFICE + "/vmlDrawing"

_CT_PREFIX = "application/vnd.openxmlformats-officedocument.spreadsheetml."
CT_WORKBOOK = _CT_PREFIX + "sheet.main+xml"
CT_WORKBOOK_MACRO = "application/vnd.ms-excel.sheet.macroEnabled.main+xml"
CT_TEMPLATE = _CT_PREFIX + "template.main+xml"
CT_TEMPLATE_MACRO = "application/vnd.ms-excel.template.macroEnabled.main+xml"
CT_WORKSHEET = _CT_PREFIX + "worksheet+xml"
CT_SHARED_STRINGS = _CT_PREFIX + "sharedStrings+xml"
CT_STYLES = _CT_PREFIX + "styles+xml"
CT_COMMENTS = _CT_PREFIX + "comments+xml"
CT_VML = "application/vnd.openxmlformats-officedocument.vmlDrawing"
CT_CUSTOM = "application/vnd.openxmlformats-officedocument.custom-properties+xml"

MAX_ROWS = 1048576
MAX_COLS = 16384
MAX_CELL_CHARS = 32767

# ---------------------------------------------------------------------------
# 单元格引用工具
# ---------------------------------------------------------------------------
_COL_CACHE: list = [""]


def col_letter(n: int) -> str:
    """列号（1 起）转列字母：1 -> "A"，27 -> "AA"，16384 -> "XFD"。"""
    if n < 1 or n > MAX_COLS:
        raise ValueError("列号超出范围 1..16384: %r" % (n,))
    if n < len(_COL_CACHE):
        return _COL_CACHE[n]
    while len(_COL_CACHE) <= n:
        k = len(_COL_CACHE)
        s = ""
        m = k
        while m:
            m, r = divmod(m - 1, 26)
            s = chr(65 + r) + s
        _COL_CACHE.append(s)
    return _COL_CACHE[n]


def col_index(col: Union[str, int]) -> int:
    """列字母或列号（1 起）转列号："A" -> 1，"XFD" -> 16384，3 -> 3。"""
    if isinstance(col, int) and not isinstance(col, bool):
        if not 1 <= col <= MAX_COLS:
            raise ValueError("列号超出范围: %r" % (col,))
        return col
    s = str(col).strip().upper()
    if not re.fullmatch(r"[A-Z]{1,3}", s):
        raise ValueError("非法列字母: %r" % (col,))
    n = 0
    for ch in s:
        n = n * 26 + ord(ch) - 64
    if n > MAX_COLS:
        raise ValueError("列超出 XFD: %r" % (col,))
    return n


_REF_RE = re.compile(r"\$?([A-Za-z]{1,3})\$?([0-9]{1,7})")


def parse_cell_ref(ref: str) -> tuple:
    """"B3" / "$B$3" -> (行号, 列号)，均 1 起。"""
    m = _REF_RE.fullmatch(ref.strip())
    if not m:
        raise ValueError("非法单元格引用: %r" % (ref,))
    r = int(m.group(2))
    if not 1 <= r <= MAX_ROWS:
        raise ValueError("行号超出范围: %r" % (ref,))
    return r, col_index(m.group(1))


def cell_ref(row: int, col: int, absolute: bool = False) -> str:
    """(行号, 列号)（1 起）-> "B3"；absolute=True 时 -> "$B$3"。"""
    if not 1 <= row <= MAX_ROWS:
        raise ValueError("行号超出范围: %r" % (row,))
    if absolute:
        return "$%s$%d" % (col_letter(col), row)
    return "%s%d" % (col_letter(col), row)


def _parse_range(rng: str) -> tuple:
    """"A1:C3" -> (r1, c1, r2, c2)，自动规范为左上到右下；单个单元格也接受。"""
    parts = rng.split(":")
    if len(parts) == 1:
        r, c = parse_cell_ref(parts[0])
        return r, c, r, c
    if len(parts) != 2:
        raise ValueError("非法区域: %r" % (rng,))
    r1, c1 = parse_cell_ref(parts[0])
    r2, c2 = parse_cell_ref(parts[1])
    return min(r1, r2), min(c1, c2), max(r1, r2), max(c1, c2)


_SIMPLE_SHEET_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_.]*")


def quote_sheet_name(name: str) -> str:
    """公式 / 定义名称中引用工作表名：简单 ASCII 名原样返回，其余（含中文、空格、符号）加单引号，内部单引号写两次。"""
    if _SIMPLE_SHEET_RE.fullmatch(name) and not re.fullmatch(r"[A-Za-z]{1,3}[0-9]+", name) \
            and name.upper() not in ("TRUE", "FALSE") and not re.fullmatch(r"[Rr][0-9]*[Cc][0-9]*", name):
        return name
    return "'" + name.replace("'", "''") + "'"


def sheet_ref(sheet: str, rng: str, absolute: bool = True) -> str:
    """生成带工作表名的引用：sheet_ref("台账", "A1:C10") -> "'台账'!$A$1:$C$10"。"""
    r1, c1, r2, c2 = _parse_range(rng)
    a = cell_ref(r1, c1, absolute)
    if (r1, c1) == (r2, c2) and ":" not in rng:
        return "%s!%s" % (quote_sheet_name(sheet), a)
    return "%s!%s:%s" % (quote_sheet_name(sheet), a, cell_ref(r2, c2, absolute))


# ---------------------------------------------------------------------------
# 文本清理与转义
# ---------------------------------------------------------------------------
_ILLEGAL_RE = re.compile("[\x00-\x08\x0b\x0c\x0e-\x1f￾￿\ud800-\udfff]")
_XESC_RE = re.compile(r"_(x[0-9A-Fa-f]{4}_)")


def _clean(s: str) -> str:
    """去掉 XML 1.0 不允许的控制字符 / 孤立代理项 / U+FFFE/FFFF，并把 CRLF、CR 统一为 LF（XML 解析器本来也会这样规范化）。"""
    if "\r" in s:
        s = s.replace("\r\n", "\n").replace("\r", "\n")
    if _ILLEGAL_RE.search(s):
        s = _ILLEGAL_RE.sub("", s)
    return s


def _esc(s: str) -> str:
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def _esc_attr(s: str) -> str:
    return (s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;")
            .replace("\n", "&#10;").replace("\t", "&#9;"))


def _st_xstring(s: str) -> str:
    """ST_Xstring 转义：文本中字面出现的 "_xHHHH_" 会被 Excel 当作字符转义，需写成 "_x005F_xHHHH_"。返回已 XML 转义的字符串。"""
    if "_x" in s:
        s = _XESC_RE.sub(r"_x005F_\1", s)
    return _esc(s)


def _needs_preserve(s: str) -> bool:
    return bool(s) and (s[0].isspace() or s[-1].isspace() or "\n" in s or "\t" in s or "  " in s)


def _t_elem(s: str) -> str:
    """<t> 元素（s 已清理）。需要时加 xml:space="preserve"。"""
    if _needs_preserve(s):
        return '<t xml:space="preserve">%s</t>' % _st_xstring(s)
    return "<t>%s</t>" % _st_xstring(s)


# ---------------------------------------------------------------------------
# 日期序列号（1900 日期系统）
# ---------------------------------------------------------------------------
_EPOCH = _dt.datetime(1899, 12, 30)


def excel_serial(v: Union[_dt.datetime, _dt.date, _dt.time]) -> float:
    """日期 / 时间 -> Excel 1900 日期系统序列号。

    datetime -> 带小数的序列号（时区信息被忽略，按墙上时间）；date -> 整数；time -> 0～1 的小数。
    1900-01-01～1900-02-28 按 Excel 的 1900 闰年兼容规则少 1。早于 1900-01-01 抛 ValueError。
    """
    if isinstance(v, _dt.datetime):
        d = v.replace(tzinfo=None) - _EPOCH
        serial = d.days + (d.seconds + d.microseconds / 1e6) / 86400.0
        day = d.days
    elif isinstance(v, _dt.date):
        day = (v - _EPOCH.date()).days
        serial = float(day)
    elif isinstance(v, _dt.time):
        return (v.hour * 3600 + v.minute * 60 + v.second + v.microsecond / 1e6) / 86400.0
    else:
        raise TypeError("需要 date / datetime / time")
    if day < 2:
        raise ValueError("Excel 1900 日期系统不支持 1900-01-01 之前的日期: %r" % (v,))
    if day < 61:
        serial -= 1
    return serial


def serial_to_datetime(serial: float) -> _dt.datetime:
    """Excel 序列号 -> datetime（四舍五入到毫秒）。excel_serial 的逆运算。"""
    if serial < 61:
        serial += 1
    ms = round(serial * 86400000)
    return _EPOCH + _dt.timedelta(milliseconds=ms)


def _num_str(v) -> str:
    """数字写入 <v> 的文本（xsd:double 词法）。"""
    if isinstance(v, int):
        return str(v)
    if isinstance(v, _decimal.Decimal):
        if not v.is_finite():
            raise ValueError("Excel 不支持 NaN / Infinity")
        f = float(v)
    else:
        f = float(v)
    if math.isnan(f) or math.isinf(f):
        raise ValueError("Excel 不支持 NaN / Infinity: %r" % (v,))
    if f == int(f) and abs(f) < 1e15:
        return str(int(f))
    return repr(f)


# ---------------------------------------------------------------------------
# 样式
# ---------------------------------------------------------------------------
_BUILTIN_NUMFMT = {
    "General": 0, "0": 1, "0.00": 2, "#,##0": 3, "#,##0.00": 4, "0%": 9, "0.00%": 10,
    "0.00E+00": 11, "# ?/?": 12, "# ??/??": 13, "h:mm": 20, "h:mm:ss": 21, "mm:ss": 45,
    "[h]:mm:ss": 46, "mmss.0": 47, "##0.0E+0": 48, "@": 49,
}
_BUILTIN_DATE_IDS = set(range(14, 23)) | {45, 46, 47}

# 字体：0 常规，1 加粗，2 超链接（蓝色下划线，主题色 10），3 斜体，4 红色加粗
_FONTS_XML = [
    '<font><sz val="11"/><color theme="1"/><name val="{f}"/><family val="2"/><scheme val="minor"/></font>',
    '<font><b/><sz val="11"/><color theme="1"/><name val="{f}"/><family val="2"/><scheme val="minor"/></font>',
    '<font><u/><sz val="11"/><color theme="10"/><name val="{f}"/><family val="2"/><scheme val="minor"/></font>',
    '<font><i/><sz val="11"/><color theme="1"/><name val="{f}"/><family val="2"/><scheme val="minor"/></font>',
    '<font><b/><sz val="11"/><color rgb="FFFF0000"/><name val="{f}"/><family val="2"/><scheme val="minor"/></font>',
]
# 填充：0 none，1 gray125（规范要求的前两个），2 表头浅蓝，3 黄色高亮
_FILLS_XML = [
    '<fill><patternFill patternType="none"/></fill>',
    '<fill><patternFill patternType="gray125"/></fill>',
    '<fill><patternFill patternType="solid"><fgColor rgb="FFD9E1F2"/><bgColor indexed="64"/></patternFill></fill>',
    '<fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/><bgColor indexed="64"/></patternFill></fill>',
]
# 边框：0 无，1 四周细线
_BORDERS_XML = [
    '<border><left/><right/><top/><bottom/><diagonal/></border>',
    '<border><left style="thin"><color indexed="64"/></left><right style="thin"><color indexed="64"/></right>'
    '<top style="thin"><color indexed="64"/></top><bottom style="thin"><color indexed="64"/></bottom><diagonal/></border>',
]

#: 可用的样式预设名（XlsxCell(style=...) / add_sheet(header_style=...)，可用 "+" 组合，如 "bold+date"）
XLSX_STYLE_PRESETS = {
    "normal": {},
    "bold": {"font": 1},
    "italic": {"font": 3},
    "red": {"font": 4},
    "link": {"font": 2, "xf": 1},
    "header": {"font": 1, "fill": 2, "border": 1, "center": True},
    "border": {"border": 1},
    "highlight": {"fill": 3},
    "wrap": {"wrap": True},
    "center": {"center": True},
    "date": {"numfmt": "yyyy-mm-dd"},
    "datetime": {"numfmt": "yyyy-mm-dd hh:mm:ss"},
    "time": {"numfmt": "hh:mm:ss"},
    "integer": {"numfmt": "0"},
    "decimal": {"numfmt": "0.00"},
    "thousands": {"numfmt": "#,##0.00"},
    "int_thousands": {"numfmt": "#,##0"},
    "percent": {"numfmt": "0.00%"},
    "text": {"numfmt": "@"},
}


class _Styles:
    """cellXfs 登记表：同一组合只登记一次，索引按首次使用顺序分配（确定性）。"""

    def __init__(self, font_name: str = "Calibri"):
        self.font_name = font_name
        self.custom_fmts: dict = {}      # code -> id (>=164)
        self.xfs: list = [(0, 0, 0, 0, False, False, 0)]
        self.xf_index: dict = {self.xfs[0]: 0}
        self._cache: dict = {}

    def numfmt_id(self, code: str) -> int:
        if code in _BUILTIN_NUMFMT:
            return _BUILTIN_NUMFMT[code]
        if code not in self.custom_fmts:
            self.custom_fmts[code] = 164 + len(self.custom_fmts)
        return self.custom_fmts[code]

    def numfmt_code(self, fid: int) -> str:
        for k, v in _BUILTIN_NUMFMT.items():
            if v == fid:
                return k
        for k, v in self.custom_fmts.items():
            if v == fid:
                return k
        if fid == 14:
            return "yyyy-mm-dd"
        if fid == 22:
            return "yyyy-mm-dd hh:mm"
        return "General"

    def resolve(self, style: Union[str, Sequence[str], None], num_fmt: Optional[str] = None) -> int:
        """样式名（可 "a+b" 组合或列表）+ 可选自定义数字格式 -> cellXfs 索引。"""
        key = (style if isinstance(style, (str, type(None))) else tuple(style), num_fmt)
        hit = self._cache.get(key)
        if hit is not None:
            return hit
        names: list = []
        if isinstance(style, str):
            names = [p.strip() for p in style.split("+") if p.strip()]
        elif style:
            names = list(style)
        spec: dict = {}
        for n in names:
            if n not in XLSX_STYLE_PRESETS:
                raise ValueError("未知样式 %r，可用：%s" % (n, ", ".join(XLSX_STYLE_PRESETS)))
            spec.update(XLSX_STYLE_PRESETS[n])
        if num_fmt:
            spec["numfmt"] = num_fmt
        fmt = self.numfmt_id(spec["numfmt"]) if spec.get("numfmt") else 0
        xf = (fmt, spec.get("font", 0), spec.get("fill", 0), spec.get("border", 0),
              bool(spec.get("wrap")), bool(spec.get("center")), spec.get("xf", 0))
        idx = self.xf_index.get(xf)
        if idx is None:
            idx = len(self.xfs)
            self.xfs.append(xf)
            self.xf_index[xf] = idx
        self._cache[key] = idx
        return idx

    def fmt_of(self, idx: int) -> str:
        return self.numfmt_code(self.xfs[idx][0])

    def xml(self) -> str:
        out = [XML_DECL, '<styleSheet xmlns="%s">' % NS_MAIN]
        if self.custom_fmts:
            out.append('<numFmts count="%d">' % len(self.custom_fmts))
            for code, fid in self.custom_fmts.items():
                out.append('<numFmt numFmtId="%d" formatCode="%s"/>' % (fid, _esc_attr(code)))
            out.append("</numFmts>")
        fn = _esc_attr(self.font_name)
        out.append('<fonts count="%d">' % len(_FONTS_XML))
        out.extend(f.replace("{f}", fn) for f in _FONTS_XML)
        out.append("</fonts>")
        out.append('<fills count="%d">%s</fills>' % (len(_FILLS_XML), "".join(_FILLS_XML)))
        out.append('<borders count="%d">%s</borders>' % (len(_BORDERS_XML), "".join(_BORDERS_XML)))
        out.append('<cellStyleXfs count="2">'
                   '<xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>'
                   '<xf numFmtId="0" fontId="2" fillId="0" borderId="0" applyNumberFormat="0" applyFill="0" '
                   'applyBorder="0" applyAlignment="0" applyProtection="0"/>'
                   '</cellStyleXfs>')
        out.append('<cellXfs count="%d">' % len(self.xfs))
        for fmt, font, fill, border, wrap, center, xfid in self.xfs:
            attrs = ['numFmtId="%d"' % fmt, 'fontId="%d"' % font, 'fillId="%d"' % fill,
                     'borderId="%d"' % border, 'xfId="%d"' % xfid]
            if fmt:
                attrs.append('applyNumberFormat="1"')
            if font:
                attrs.append('applyFont="1"')
            if fill:
                attrs.append('applyFill="1"')
            if border:
                attrs.append('applyBorder="1"')
            if wrap or center:
                attrs.append('applyAlignment="1"')
                al = []
                if center:
                    al.append('horizontal="center" vertical="center"')
                if wrap:
                    al.append('wrapText="1"')
                out.append("<xf %s><alignment %s/></xf>" % (" ".join(attrs), " ".join(al)))
            else:
                out.append("<xf %s/>" % " ".join(attrs))
        out.append("</cellXfs>")
        out.append('<cellStyles count="2"><cellStyle name="Hyperlink" xfId="1" builtinId="8"/>'
                   '<cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>')
        out.append('<dxfs count="0"/><tableStyles count="0" defaultTableStyle="TableStyleMedium2" '
                   'defaultPivotStyle="PivotStyleLight16"/>')
        out.append("</styleSheet>")
        return "".join(out)


def _is_date_fmt(code: str) -> bool:
    """数字格式代码是否为日期 / 时间格式（去掉引号文本、[颜色] 等后看是否含 y m d h s）。"""
    c = re.sub(r'"[^"]*"|\\.|\[[^\]]*\]', "", code)
    return bool(re.search(r"[ymdhsYMDHS]", c)) and "General" not in code


def _fmt_datetime(v: _dt.datetime, code: str) -> str:
    """按数字格式代码把日期渲染为显示文本（覆盖 y/m/d/h/s 常见组合；引号内文字与中文字面量原样保留）。

    m / mm 紧跟在 h / hh 之后、或紧接着 s / ss 时表示分钟，否则表示月份（与 Excel 规则一致）。
    """
    code = re.sub(r"\[(h+|m+|s+)\]", r"\1", code, flags=re.I)
    code = re.sub(r"\[[^\]]*\]", "", code).split(";")[0]
    toks = re.findall(r'"[^"]*"|\\.|yyyy|yy|mmmm|mmm|mm|m|dddd|ddd|dd|d|hh|h|ss|s|.', code, re.I)
    sig = [i for i, t in enumerate(toks) if re.fullmatch(r"(?i)y+|m+|d+|h+|s+", t)]
    out = []
    for i, t in enumerate(toks):
        lt = t.lower()
        if t.startswith('"'):
            out.append(t[1:-1])
        elif t.startswith("\\"):
            out.append(t[1:])
        elif lt == "yyyy":
            out.append("%04d" % v.year)
        elif lt == "yy":
            out.append("%02d" % (v.year % 100))
        elif lt in ("mm", "m"):
            k = sig.index(i)
            prev = toks[sig[k - 1]].lower() if k > 0 else ""
            nxt = toks[sig[k + 1]].lower() if k + 1 < len(sig) else ""
            minute = prev.startswith("h") or nxt.startswith("s")
            val = v.minute if minute else v.month
            out.append("%02d" % val if lt == "mm" else str(val))
        elif lt == "mmmm":
            out.append(v.strftime("%B"))
        elif lt == "mmm":
            out.append(v.strftime("%b"))
        elif lt == "dd":
            out.append("%02d" % v.day)
        elif lt == "d":
            out.append(str(v.day))
        elif lt in ("dddd", "ddd"):
            out.append(v.strftime("%A" if lt == "dddd" else "%a"))
        elif lt in ("hh", "h"):
            out.append("%02d" % v.hour if lt == "hh" else str(v.hour))
        elif lt in ("ss", "s"):
            out.append("%02d" % v.second if lt == "ss" else str(v.second))
        else:
            out.append(t)
    return "".join(out)


def _general_display(v) -> str:
    """数字在“常规”格式下的近似显示文本（最多 10 位有效数字）。"""
    if isinstance(v, int):
        return str(v)
    f = float(v)
    if f == int(f) and abs(f) < 1e11:
        return str(int(f))
    s = "%.10g" % f
    if "e" in s:
        mant, exp = s.split("e")
        e = int(exp)
        s = "%sE%s%02d" % (mant, "+" if e >= 0 else "-", abs(e))
    return s


def _num_display(v, code: str) -> str:
    """按（常见）数字格式渲染数字显示文本。"""
    f = float(v)
    if code in ("General", ""):
        return _general_display(v)
    if code == "0":
        return "%d" % round(f)
    m = re.fullmatch(r"(#,##)?0(\.0+)?(%?)", code)
    if m:
        dec = len(m.group(2)) - 1 if m.group(2) else 0
        if m.group(3):
            f *= 100
        s = ("{:,.%df}" if m.group(1) else "{:.%df}") % dec
        return s.format(f) + m.group(3)
    if code == "0.00E+00":
        mant, exp = ("%.2E" % f).split("E")
        return "%sE%s%02d" % (mant, exp[0], abs(int(exp)))
    if code == "@":
        return _general_display(v)
    return _general_display(v)


# ---------------------------------------------------------------------------
# 单元格与工作表
# ---------------------------------------------------------------------------
class XlsxCell:
    """显式单元格：值 + 样式 / 数字格式 / 公式。模块内别名 Cell。

    value    值：str / int / float / Decimal / bool / date / datetime / time / None；
             有 formula 时是公式的缓存结果（可为 None，此时只写 <f> 并让 Excel 打开时重算）。
    style    样式预设名，见 XLSX_STYLE_PRESETS（"bold"、"date"、"header"、"bold+wrap" ……），或名称列表。
    num_fmt  自定义数字格式代码（如 "0.000"、"yyyy\"年\"m\"月\"d\"日\""），覆盖 style 里的数字格式。
    formula  公式文本，不带前导 "="（带了也会自动去掉），如 "SUM(B2:B10)"。
    inline   True 时字符串写成内联字符串（t="inlineStr"），不进 sharedStrings.xml。
    """

    __slots__ = ("value", "style", "num_fmt", "formula", "inline")

    def __init__(self, value: Any = None, style: Union[str, Sequence[str], None] = None,
                 num_fmt: Optional[str] = None, formula: Optional[str] = None, inline: bool = False):
        self.value = value
        self.style = style
        self.num_fmt = num_fmt
        self.formula = formula[1:] if formula and formula.startswith("=") else formula
        self.inline = inline

    def __repr__(self):
        return "XlsxCell(%r, style=%r, formula=%r)" % (self.value, self.style, self.formula)


Cell = XlsxCell  # 便捷别名（不放进 __all__，避免与 docx/pptx 的同名类冲突）

_SHEET_NAME_BAD = re.compile(r"[\[\]:*?/\\]")
_VALID_STATES = ("visible", "hidden", "veryHidden")


def _norm_comment(v, default_author: str) -> tuple:
    """批注值规范化为 (作者, 内容, 是否常显)。"""
    if isinstance(v, str):
        return default_author, v, False
    if isinstance(v, dict):
        return v.get("author", default_author), v["text"], bool(v.get("visible", False))
    v = tuple(v)
    if len(v) == 2:
        return v[0], v[1], False
    if len(v) == 3:
        return v[0], v[1], bool(v[2])
    raise ValueError("批注应为 文本 / (作者, 文本) / (作者, 文本, 常显) / {author,text,visible}")


class XlsxSheet:
    """一个工作表。由 XlsxBuilder.add_sheet 创建；之后仍可用下列方法追加内容。

    属性：name、state、rows（二维列表，rows[0] 是第 1 行）、col_widths（列号 -> 宽度）、
    hidden_rows（1 起行号集合）、hidden_cols（1 起列号集合）、merges、comments、hyperlinks、freeze、tab_color。
    """

    def __init__(self, name: str, state: str = "visible"):
        self.name = name
        self.state = state
        self.rows: list = []
        self.col_widths: dict = {}
        self.hidden_rows: set = set()
        self.hidden_cols: set = set()
        self.row_heights: dict = {}
        self.merges: list = []
        self.comments: dict = {}       # ref -> (author, text, visible)
        self.hyperlinks: dict = {}     # ref -> (target, tooltip)
        self.freeze: Optional[str] = None
        self.tab_color: Optional[str] = None
        self.header = True
        self.header_style = "header"
        self.auto_width = True
        self.default_comment_author = ""

    # -- 追加内容 ----------------------------------------------------------
    def append(self, row: Sequence) -> int:
        """在末尾追加一行，返回其行号（1 起）。"""
        self.rows.append(list(row))
        return len(self.rows)

    def set(self, ref: str, value: Any) -> None:
        """设置单元格值（ref 如 "D7"；超出现有范围会自动扩展，中间留空）。"""
        r, c = parse_cell_ref(ref)
        while len(self.rows) < r:
            self.rows.append([])
        row = self.rows[r - 1]
        if not isinstance(row, list):
            row = list(row)
            self.rows[r - 1] = row
        while len(row) < c:
            row.append(None)
        row[c - 1] = value

    def merge(self, rng: str) -> None:
        """合并区域，如 "A1:C1"（不能与已有合并区重叠）。"""
        r1, c1, r2, c2 = _parse_range(rng)
        if (r1, c1) == (r2, c2):
            raise ValueError("合并区域至少两个单元格: %r" % (rng,))
        for (a1, b1, a2, b2) in self.merges:
            if not (r2 < a1 or r1 > a2 or c2 < b1 or c1 > b2):
                raise ValueError("合并区域重叠: %r" % (rng,))
        self.merges.append((r1, c1, r2, c2))

    def comment(self, ref: str, text: str, author: Optional[str] = None, visible: bool = False) -> None:
        """给单元格加批注。author 缺省用 add_sheet / 文档 creator 的默认作者。"""
        parse_cell_ref(ref)
        self.comments[ref.replace("$", "").upper()] = (
            self.default_comment_author if author is None else author, text, visible)

    def hyperlink(self, ref: str, target: str, tooltip: Optional[str] = None) -> None:
        """给单元格加外部超链接（URL、mailto:、file:///、UNC 路径 \\\\host\\share 均可）。"""
        parse_cell_ref(ref)
        self.hyperlinks[ref.replace("$", "").upper()] = (target, tooltip)

    def hide_rows(self, *rows: int) -> None:
        """隐藏行（1 起行号）。"""
        for r in rows:
            if not 1 <= int(r) <= MAX_ROWS:
                raise ValueError("行号超出范围: %r" % (r,))
            self.hidden_rows.add(int(r))

    def hide_cols(self, *cols: Union[str, int]) -> None:
        """隐藏列（列字母或 1 起列号）。"""
        for c in cols:
            self.hidden_cols.add(col_index(c))

    def set_col_width(self, col: Union[str, int], width: float) -> None:
        """设置列宽（Excel 字符宽度单位，如 8.43、20）。"""
        self.col_widths[col_index(col)] = float(width)


# ---------------------------------------------------------------------------
# VML / 主题模板
# ---------------------------------------------------------------------------
_VML_HEAD = (
    '<xml xmlns:v="urn:schemas-microsoft-com:vml"\r\n'
    ' xmlns:o="urn:schemas-microsoft-com:office:office"\r\n'
    ' xmlns:x="urn:schemas-microsoft-com:office:excel">\r\n'
    ' <o:shapelayout v:ext="edit">\r\n'
    '  <o:idmap v:ext="edit" data="%d"/>\r\n'
    ' </o:shapelayout><v:shapetype id="_x0000_t202" coordsize="21600,21600" o:spt="202"\r\n'
    '  path="m,l,21600r21600,l21600,xe">\r\n'
    '  <v:stroke joinstyle="miter"/>\r\n'
    '  <v:path gradientshapeok="t" o:connecttype="rect"/>\r\n'
    ' </v:shapetype>'
)

_VML_SHAPE = (
    '<v:shape id="_x0000_s%d" type="#_x0000_t202" style=\'position:absolute;\r\n'
    '  margin-left:%.2fpt;margin-top:%.2fpt;width:108pt;height:59.25pt;z-index:%d;\r\n'
    '  visibility:%s\' fillcolor="#ffffe1" o:insetmode="auto">\r\n'
    '  <v:fill color2="#ffffe1"/>\r\n'
    '  <v:shadow on="t" color="black" obscured="t"/>\r\n'
    '  <v:path o:connecttype="none"/>\r\n'
    '  <v:textbox style=\'mso-direction-alt:auto\'>\r\n'
    '   <div style=\'text-align:left\'></div>\r\n'
    '  </v:textbox>\r\n'
    '  <x:ClientData ObjectType="Note">\r\n'
    '   <x:MoveWithCells/>\r\n'
    '   <x:SizeWithCells/>\r\n'
    '   <x:Anchor>\r\n'
    '    %s</x:Anchor>\r\n'
    '   <x:AutoFill>False</x:AutoFill>\r\n'
    '   <x:Row>%d</x:Row>\r\n'
    '   <x:Column>%d</x:Column>\r\n'
    '%s'
    '  </x:ClientData>\r\n'
    ' </v:shape>'
)


def _theme_xml(minor_latin: str = "Calibri") -> str:
    """Office 2013+ 风格的主题（clrScheme / fontScheme / fmtScheme 完整）。"""
    clr = [("dk1", '<a:sysClr val="windowText" lastClr="000000"/>'),
           ("lt1", '<a:sysClr val="window" lastClr="FFFFFF"/>'),
           ("dk2", '<a:srgbClr val="44546A"/>'), ("lt2", '<a:srgbClr val="E7E6E6"/>'),
           ("accent1", '<a:srgbClr val="4472C4"/>'), ("accent2", '<a:srgbClr val="ED7D31"/>'),
           ("accent3", '<a:srgbClr val="A5A5A5"/>'), ("accent4", '<a:srgbClr val="FFC000"/>'),
           ("accent5", '<a:srgbClr val="5B9BD5"/>'), ("accent6", '<a:srgbClr val="70AD47"/>'),
           ("hlink", '<a:srgbClr val="0563C1"/>'), ("folHlink", '<a:srgbClr val="954F72"/>')]
    a = 'xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'

    def fonts(latin):
        return ('<a:latin typeface="%s" panose="020F0502020204030204"/><a:ea typeface=""/><a:cs typeface=""/>'
                '<a:font script="Jpan" typeface="游ゴシック"/><a:font script="Hang" typeface="맑은 고딕"/>'
                '<a:font script="Hans" typeface="等线"/><a:font script="Hant" typeface="新細明體"/>'
                '<a:font script="Arab" typeface="Arial"/><a:font script="Hebr" typeface="Arial"/>'
                '<a:font script="Thai" typeface="Tahoma"/>' % _esc_attr(latin))

    ph = '<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>'
    grad = ('<a:gradFill rotWithShape="1"><a:gsLst>'
            '<a:gs pos="0"><a:schemeClr val="phClr"><a:lumMod val="110000"/><a:satMod val="105000"/><a:tint val="67000"/></a:schemeClr></a:gs>'
            '<a:gs pos="50000"><a:schemeClr val="phClr"><a:lumMod val="105000"/><a:satMod val="103000"/><a:tint val="73000"/></a:schemeClr></a:gs>'
            '<a:gs pos="100000"><a:schemeClr val="phClr"><a:lumMod val="105000"/><a:satMod val="109000"/><a:tint val="81000"/></a:schemeClr></a:gs>'
            '</a:gsLst><a:lin ang="5400000" scaled="0"/></a:gradFill>')
    ln = '<a:ln w="%d" cap="flat" cmpd="sng" algn="ctr">' + ph + '<a:prstDash val="solid"/><a:miter lim="800000"/></a:ln>'
    return (XML_DECL +
            '<a:theme %s name="Office Theme"><a:themeElements><a:clrScheme name="Office">' % a +
            "".join("<a:%s>%s</a:%s>" % (n, v, n) for n, v in clr) +
            '</a:clrScheme><a:fontScheme name="Office"><a:majorFont>' + fonts("Calibri Light") +
            '</a:majorFont><a:minorFont>' + fonts(minor_latin) + '</a:minorFont></a:fontScheme>'
            '<a:fmtScheme name="Office"><a:fillStyleLst>' + ph + grad + grad + '</a:fillStyleLst>'
            '<a:lnStyleLst>' + (ln % 6350) + (ln % 12700) + (ln % 19050) + '</a:lnStyleLst>'
            '<a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle>'
            '<a:effectStyle><a:effectLst><a:outerShdw blurRad="57150" dist="19050" dir="5400000" algn="ctr" rotWithShape="0">'
            '<a:srgbClr val="000000"><a:alpha val="63000"/></a:srgbClr></a:outerShdw></a:effectLst></a:effectStyle>'
            '</a:effectStyleLst><a:bgFillStyleLst>' + ph +
            '<a:solidFill><a:schemeClr val="phClr"><a:tint val="95000"/><a:satMod val="170000"/></a:schemeClr></a:solidFill>'
            + grad + '</a:bgFillStyleLst></a:fmtScheme></a:themeElements>'
            '<a:objectDefaults/><a:extraClrSchemeLst/></a:theme>')


# ---------------------------------------------------------------------------
# 构建器
# ---------------------------------------------------------------------------
_NAME_RE = re.compile(r"[A-Za-z_\\\u0080-￿][A-Za-z0-9_.\\?\u0080-￿]*")


class XlsxBuilder:
    """xlsx / xlsm 工作簿构建器。

    参数：
        dt              文档属性 created / modified 与 zip 条目时间，默认 DEFAULT_DT。
        shared_strings  True（默认）字符串进 sharedStrings.xml；False 全部写成内联字符串（仍会写一个空的 sharedStrings.xml）。
        font_name       默认字体名（styles.xml 与主题 minor latin），默认 "Calibri"。
        heading_lang    app.xml HeadingPairs 标签语言："zh"（工作表 / 命名范围，中文版 Excel）或 "en"（Worksheets / Named Ranges）。
        theme           是否写 xl/theme/theme1.xml（默认 True）。
        marker          True（默认）时若所有文本中都没有测试标记 TEST SAMPLE - FICTIONAL DATA，就自动把它加进 core 属性 keywords。
    """

    def __init__(self, dt: Optional[_dt.datetime] = None, shared_strings: bool = True,
                 font_name: str = "Calibri", heading_lang: str = "zh", theme: bool = True,
                 marker: bool = True):
        self.dt = dt or DEFAULT_DT
        self.shared_strings = shared_strings
        self.font_name = font_name
        self.heading_lang = heading_lang
        self.theme = theme
        self.marker = marker
        self.sheets: list = []
        self.names: list = []          # (name, ref, local_index_or_None, hidden, comment)
        self.props: dict = {"creator": "", "created": None, "modified": None}
        self.custom_props: dict = {}
        self.active: Optional[Union[int, str]] = None

    # -- 工作表 -------------------------------------------------------------
    def add_sheet(self, name: str, rows: Iterable[Sequence] = (), state: str = "visible", *,
                  col_widths: Union[dict, Sequence, None] = None,
                  hidden_rows: Iterable[int] = (), hidden_cols: Iterable[Union[str, int]] = (),
                  row_heights: Optional[dict] = None,
                  merges: Iterable[str] = (), comments: Optional[dict] = None,
                  hyperlinks: Optional[dict] = None, freeze: Optional[str] = None,
                  header: bool = True, header_style: str = "header", tab_color: Optional[str] = None,
                  comment_author: Optional[str] = None, auto_width: bool = True) -> XlsxSheet:
        """添加工作表并返回 XlsxSheet。

        name          工作表名：≤31 字符，不含 [ ] : * ? / \\，不以单引号开头或结尾，不能叫 History，不区分大小写唯一。
        rows          行序列（可为生成器），每行是值序列；值可以是 str/int/float/Decimal/bool/date/datetime/time/None 或 XlsxCell。
                      rows[0] 写在第 1 行。≥ 10^15 的整数会写成文本（Excel 只有 15 位精度），证件号等请直接传 str。
        state         "visible" / "hidden" / "veryHidden"（veryHidden 在 Excel 界面里无法取消隐藏，只能通过 VBA）。
        col_widths    列宽：{"A": 20, 3: 12}（列字母或 1 起列号）或列表 [20, 12, ...]（从 A 列起）。
        hidden_rows   要隐藏的行号（1 起，Excel 行号）。行里没有数据也会写出空的隐藏行。
        hidden_cols   要隐藏的列（列字母或 1 起列号）。
        row_heights   {行号: 磅值} 自定义行高。
        merges        合并区域列表，如 ["A1:C1", "D2:D5"]。
        comments      {"B2": ("作者", "内容")}，也可为 "内容"、(作者, 内容, 常显) 或 {"author","text","visible"}。
        hyperlinks    {"C5": "https://example.com/x"} 或 {"C5": ("\\\\fs01.example\\share", "提示")}。
        freeze        冻结窗格左上角单元格，如 "A2"（冻结首行）、"B2"（首行首列）。
        header        True（默认）时第 1 行中没有显式样式的单元格使用 header_style（默认 "header"：加粗 + 浅蓝底 + 细边框 + 居中）。
        header_style  表头样式预设名，如 "bold"。
        tab_color     标签颜色 ARGB / RGB 十六进制，如 "FF0000"。
        comment_author  该表批注的默认作者（缺省为文档 creator）。
        auto_width    True（默认）时对没有显式列宽的列按前 2000 行内容估算列宽（中日韩字符按 2 计），
                      只在内容超过默认宽度 8.43 时写 <col>，避免日期 / 长文本在 Excel 里显示成 ####。
        """
        if state not in _VALID_STATES:
            raise ValueError("state 必须是 %s 之一" % (_VALID_STATES,))
        self._check_sheet_name(name)
        sh = XlsxSheet(name, state)
        sh.rows = [r if isinstance(r, list) else list(r) for r in rows]
        if isinstance(col_widths, dict):
            for k, w in col_widths.items():
                sh.set_col_width(k, w)
        elif col_widths:
            for i, w in enumerate(col_widths, 1):
                if w is not None:
                    sh.set_col_width(i, w)
        sh.hide_rows(*hidden_rows)
        sh.hide_cols(*hidden_cols)
        for r, h in (row_heights or {}).items():
            sh.row_heights[int(r)] = float(h)
        for m in merges:
            sh.merge(m)
        sh.default_comment_author = comment_author
        for ref, v in (comments or {}).items():
            a, t, vis = _norm_comment(v, comment_author)
            sh.comment(ref, t, a, vis)
        for ref, v in (hyperlinks or {}).items():
            if isinstance(v, str):
                sh.hyperlink(ref, v)
            else:
                sh.hyperlink(ref, v[0], v[1] if len(v) > 1 else None)
        if freeze:
            r, c = parse_cell_ref(freeze)
            if (r, c) != (1, 1):
                sh.freeze = cell_ref(r, c)
        if tab_color:
            tc = tab_color.lstrip("#").upper()
            if not re.fullmatch(r"[0-9A-F]{6}|[0-9A-F]{8}", tc):
                raise ValueError("tab_color 应为 6 或 8 位十六进制")
            sh.tab_color = tc if len(tc) == 8 else "FF" + tc
        sh.header = header
        sh.header_style = header_style
        sh.auto_width = auto_width
        self.sheets.append(sh)
        return sh

    def _check_sheet_name(self, name: str) -> None:
        if not isinstance(name, str) or not name:
            raise ValueError("工作表名不能为空")
        if len(name.encode("utf-16-le")) // 2 > 31:
            raise ValueError("工作表名超过 31 个字符: %r" % (name,))
        if _SHEET_NAME_BAD.search(name) or name.startswith("'") or name.endswith("'"):
            raise ValueError("工作表名含非法字符 [ ] : * ? / \\ 或以单引号开头 / 结尾: %r" % (name,))
        if _ILLEGAL_RE.search(name):
            raise ValueError("工作表名含控制字符: %r" % (name,))
        if name.lower() == "history":
            raise ValueError("工作表名 History 为 Excel 保留名")
        if any(s.name.lower() == name.lower() for s in self.sheets):
            raise ValueError("工作表名重复（不区分大小写）: %r" % (name,))

    def sheet(self, name: str) -> XlsxSheet:
        """按名称取已添加的工作表。"""
        for s in self.sheets:
            if s.name == name:
                return s
        raise KeyError(name)

    def set_active(self, sheet: Union[int, str]) -> None:
        """设置打开时的激活工作表（0 起索引或名称）；必须是 visible 的表，build 时校验。默认第一个可见表。"""
        self.active = sheet

    # -- 定义名称 -----------------------------------------------------------
    def define_name(self, name: str, ref: str, local_sheet: Union[int, str, None] = None,
                    hidden: bool = False, comment: Optional[str] = None) -> None:
        """定义名称（workbook.xml definedNames）。

        name         名称，如 "数据库口令"、"_xlnm.Print_Area"（内置名必须给 local_sheet）。
        ref          引用 / 公式文本，不带 "="，如 "'台账'!$A$1:$C$10"、"汇总!$B$2"、"0.13"、"\"字符串常量\""。
                     可用 sheet_ref("台账", "A1:C10") 生成。
        local_sheet  None 为全局名；否则为工作表级名（0 起索引或工作表名），写成 localSheetId。
        hidden       True 写 hidden="1"（名称管理器里不可见）。
        comment      名称备注（definedName/@comment）。
        """
        if not _NAME_RE.fullmatch(name) or re.fullmatch(r"[A-Za-z]{1,3}[0-9]+", name) \
                or re.fullmatch(r"[RrCc]", name):
            raise ValueError("非法名称（须以字母 / 下划线 / 反斜杠开头，不含空格，不能像单元格引用）: %r" % (name,))
        if name.startswith("_xlnm.") and local_sheet is None:
            raise ValueError("内置名称 %s 必须指定 local_sheet" % name)
        ref = ref[1:] if ref.startswith("=") else ref
        for n in self.names:
            if n[0].upper() == name.upper() and n[2] == local_sheet:
                raise ValueError("同一作用域内名称重复: %r" % (name,))
        self.names.append((name, ref, local_sheet, hidden, comment))

    # -- 属性 -------------------------------------------------------------
    def properties(self, title: str = "", subject: str = "", creator: str = "", keywords: str = "",
                   description: str = "", last_modified_by: str = "", category: str = "",
                   content_status: str = "", company: str = "", manager: str = "", revision: int = 1,
                   created: Optional[_dt.datetime] = None, modified: Optional[_dt.datetime] = None,
                   custom: Optional[dict] = None) -> None:
        """设置文档属性。

        core.xml：title 标题、subject 主题、creator 作者、keywords 关键词、description 备注、
                  last_modified_by 最后修改者（缺省同 creator）、category 类别、content_status 状态、revision 修订号、
                  created / modified 时间（缺省为构建器 dt）。
        app.xml：company 公司、manager 经理（另自动写 HeadingPairs / TitlesOfParts）。
        custom   自定义属性 docProps/custom.xml：{名称: 值}，值可为 str / int / float / bool / datetime。
        """
        self.props.update(dict(title=title, subject=subject, creator=creator, keywords=keywords,
                               description=description, last_modified_by=last_modified_by,
                               category=category, content_status=content_status, company=company,
                               manager=manager, revision=revision, created=created, modified=modified))
        if custom:
            self.custom_props.update(custom)

    # -- 构建 -------------------------------------------------------------
    def build(self, macro: bool = False, template: bool = False, path=None,
              vba_bin: Optional[bytes] = None, vba_module_code: Optional[str] = None) -> Artifact:
        """生成工作簿。

        macro     True 生成宏启用工作簿 xlsm（内容类型 macroEnabled.main+xml，带 xl/vbaProject.bin）。
        template  True 生成模板（xltx / xltm）。
        path      给出时同时写盘。
        vba_bin   自定义 vbaProject.bin 字节；缺省用 fmtkit.vba.vba_project_bin(host="excel", excel_sheets=[Sheet1..SheetN])
                  生成真正的 CFB（文档模块 codeName 与各表 <sheetPr codeName> 一致）；fmtkit.vba 不可用时回退
                  _opc.vba_project_bin("excel")（占位）。
        vba_module_code  标准模块 Module1 的 VBA 源码（仅 macro=True 且未给 vba_bin 时有效）；None 用无害示例。
        返回 Artifact：data、texts（工作表名、字符串单元格、数字显示文本、公式、批注作者与内容、超链接、定义名称、属性值）、
        ext（xlsx/xlsm/xltx/xltm）、meta（sheets、shared_strings、unique_strings、cells、vba_real 等）。
        """
        if not self.sheets:
            raise ValueError("至少需要一个工作表")
        visible = [i for i, s in enumerate(self.sheets) if s.state == "visible"]
        if not visible:
            raise ValueError("至少需要一个 visible 工作表（Excel 不允许全部隐藏）")
        active = self._active_index()
        if self.sheets[active].state != "visible":
            raise ValueError("激活工作表必须是 visible: %r" % self.sheets[active].name)

        styles = _Styles(self.font_name)
        sst: dict = {}
        sst_list: list = []
        sst_count = [0]
        texts: list = []
        seen_text: set = set()

        def add_text(t):
            if t and t not in seen_text:
                seen_text.add(t)
                texts.append(t)

        for s in self.sheets:
            add_text(s.name)

        pkg = _opc.Package(self.dt)
        ext = ("xltm" if macro else "xltx") if template else ("xlsm" if macro else "xlsx")
        wb_ct = (CT_TEMPLATE_MACRO if macro else CT_TEMPLATE) if template else \
            (CT_WORKBOOK_MACRO if macro else CT_WORKBOOK)
        pkg.root_rels.add(_opc.RT_OFFICE_DOC, "xl/workbook.xml")
        wb_rels = pkg.rels_for("xl/workbook.xml")

        sheet_parts = []
        meta_sheets = []
        comment_no = 0
        total_cells = 0
        has_uncached_formula = False
        for idx, sh in enumerate(self.sheets):
            n = idx + 1
            rels = _opc.Rels()
            xml, info = self._sheet_xml(sh, idx, styles, sst, sst_list, sst_count, add_text, rels,
                                        selected=(idx == active), macro=macro)
            total_cells += info["cells"]
            has_uncached_formula = has_uncached_formula or info["uncached_formula"]
            part = "xl/worksheets/sheet%d.xml" % n
            sheet_parts.append((part, xml))
            if sh.comments:
                comment_no += 1
                cpart = "xl/comments%d.xml" % comment_no
                vpart = "xl/drawings/vmlDrawing%d.vml" % comment_no
                cxml, vxml = self._comments_xml(sh, comment_no, add_text)
                vid = rels.add(RT_VML, "../drawings/vmlDrawing%d.vml" % comment_no)
                rels.add(_opc.RT_COMMENTS, "../comments%d.xml" % comment_no)
                xml = xml.replace("</worksheet>", '<legacyDrawing r:id="%s"/></worksheet>' % vid)
                sheet_parts[-1] = (part, xml)
                sheet_parts.append((cpart, cxml))
                sheet_parts.append((vpart, vxml))
                info["comments_part"] = cpart
                info["vml_part"] = vpart
            if len(rels):
                pkg.part_rels[part] = rels
            info.update(name=sh.name, state=sh.state, part=part)
            meta_sheets.append(info)

        # 工作簿关系：sheets 先，再 theme / styles / sharedStrings / vba（与 Excel 一致）
        sheet_rids = [wb_rels.add(RT_WORKSHEET, "worksheets/sheet%d.xml" % (i + 1))
                      for i in range(len(self.sheets))]
        if self.theme:
            wb_rels.add(_opc.RT_THEME, "theme/theme1.xml")
        wb_rels.add(_opc.RT_STYLES, "styles.xml")
        wb_rels.add(RT_SHARED_STRINGS, "sharedStrings.xml")
        vba_real = None
        if macro:
            if vba_bin is None:
                try:
                    from .. import vba as _vba
                    vba_bin = _vba.vba_project_bin(host="excel", module_code=vba_module_code,
                                                   excel_sheets=["Sheet%d" % (i + 1) for i in range(len(self.sheets))])
                    vba_real = True
                except ImportError:
                    vba_bin, vba_real = _opc.vba_project_bin("excel", vba_module_code)
            else:
                vba_real = vba_bin[:8] == b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"
            wb_rels.add(_opc.RT_VBA, "vbaProject.bin")
            pkg.ct.default("bin", _opc.CT_VBA)
        if any(s.comments for s in self.sheets):
            pkg.ct.default("vml", CT_VML)

        # 属性与文本
        p = self.props
        prop_texts = [p.get(k) for k in ("title", "subject", "creator", "keywords", "description",
                                         "last_modified_by", "category", "content_status", "company",
                                         "manager")]
        keywords = p.get("keywords", "") or ""
        if self.marker and not any(TEST_MARKER in t for t in texts) \
                and not any(TEST_MARKER in (x or "") for x in prop_texts) \
                and not any(TEST_MARKER in str(k) + str(v) for k, v in self.custom_props.items()):
            keywords = (keywords + " " + TEST_MARKER).strip()

        # 写部件（顺序：workbook、sheets、theme、styles、sharedStrings、docProps）
        pkg.add_part("xl/workbook.xml", self._workbook_xml(sheet_rids, active, visible[0], macro, add_text,
                                                         has_uncached_formula), wb_ct)
        for part, data in sheet_parts:
            if part.endswith(".vml"):
                pkg.add_part(part, data)
            elif "/comments" in part:
                pkg.add_part(part, data, CT_COMMENTS)
            else:
                pkg.add_part(part, data, CT_WORKSHEET)
        if self.theme:
            pkg.add_part("xl/theme/theme1.xml", _theme_xml(self.font_name), _opc.CT_THEME)
        pkg.add_part("xl/styles.xml", styles.xml(), CT_STYLES)
        sst_xml = ['%s<sst xmlns="%s" count="%d" uniqueCount="%d">' % (XML_DECL, NS_MAIN, sst_count[0], len(sst_list))]
        sst_xml.extend("<si>%s</si>" % _t_elem(s) for s in sst_list)
        sst_xml.append("</sst>")
        pkg.add_part("xl/sharedStrings.xml", "".join(sst_xml), CT_SHARED_STRINGS)
        if macro:
            pkg.add_part("xl/vbaProject.bin", vba_bin)

        core = _opc.core_xml(title=_clean(p.get("title") or ""), subject=_clean(p.get("subject") or ""),
                             creator=_clean(p.get("creator") or ""), keywords=_clean(keywords),
                             description=_clean(p.get("description") or ""),
                             last_modified_by=_clean(p.get("last_modified_by") or ""),
                             revision=int(p.get("revision") or 1),
                             created=p.get("created") or self.dt, modified=p.get("modified") or p.get("created") or self.dt,
                             category=_clean(p.get("category") or ""),
                             content_status=_clean(p.get("content_status") or ""))
        app = _opc.app_xml(application="Microsoft Excel", company=_clean(p.get("company") or ""),
                           manager=_clean(p.get("manager") or ""), app_version="16.0300",
                           extra_xml=self._heading_pairs_xml(add_text))
        pkg.add_core_app(core, app)
        for t in prop_texts:
            add_text(_clean(t or ""))
        if keywords != (p.get("keywords") or ""):
            add_text(keywords)
        if self.custom_props:
            pkg.add_part("docProps/custom.xml", self._custom_xml(add_text), CT_CUSTOM)
            pkg.root_rels.add(_opc.RT_CUSTOM, "docProps/custom.xml")

        data = pkg.to_bytes()
        meta = {"sheets": meta_sheets, "shared_strings": sst_count[0], "unique_strings": len(sst_list),
                "cells": total_cells, "macro": macro, "template": template, "active_sheet": active,
                "content_type": wb_ct, "defined_names": [n[0] for n in self.names]}
        if macro:
            meta["vba_real"] = vba_real
        if has_uncached_formula:
            meta["full_calc_on_load"] = True
        art = Artifact(data=data, texts=texts, ext=ext, meta=meta)
        save(art, path)
        return art

    # -- 内部：各部件 -------------------------------------------------------
    def _active_index(self) -> int:
        if self.active is None:
            return next(i for i, s in enumerate(self.sheets) if s.state == "visible")
        if isinstance(self.active, int):
            if not 0 <= self.active < len(self.sheets):
                raise ValueError("激活工作表索引越界")
            return self.active
        for i, s in enumerate(self.sheets):
            if s.name == self.active:
                return i
        raise ValueError("未知工作表: %r" % (self.active,))

    def _local_index(self, local) -> Optional[int]:
        if local is None:
            return None
        if isinstance(local, int):
            if not 0 <= local < len(self.sheets):
                raise ValueError("localSheetId 越界: %r" % local)
            return local
        for i, s in enumerate(self.sheets):
            if s.name == local:
                return i
        raise ValueError("未知工作表: %r" % (local,))

    def _sheet_xml(self, sh: XlsxSheet, idx: int, styles: _Styles, sst: dict, sst_list: list,
                   sst_count: list, add_text, rels: _opc.Rels, selected: bool, macro: bool) -> tuple:
        use_sst = self.shared_strings
        hdr_style = styles.resolve(sh.header_style) if sh.header else 0
        date_style = styles.resolve("date")
        dt_style = styles.resolve("datetime")
        time_style = styles.resolve("time")
        num_seen: set = set()
        date_cache: dict = {}
        fmt_info: dict = {}
        rows_xml: list = []
        ap = rows_xml.append
        max_col = 0
        max_row = 0
        cells = 0
        uncached = False
        hidden_rows = sh.hidden_rows
        row_heights = sh.row_heights
        special_rows = sorted(set(hidden_rows) | set(row_heights))
        sp_i = 0
        cl = col_letter
        letters = [""] + [col_letter(i) for i in range(1, 65)]
        ncl = len(letters)
        nrows = len(sh.rows)
        if nrows > MAX_ROWS:
            raise ValueError("行数超过 1048576")

        def emit_empty_rows(upto: int):
            nonlocal sp_i
            while sp_i < len(special_rows) and special_rows[sp_i] < upto:
                r = special_rows[sp_i]
                ap('<row r="%d"%s/>' % (r, self._row_attrs(r, hidden_rows, row_heights)))
                sp_i += 1

        for ri, row in enumerate(sh.rows):
            rn = ri + 1
            if not row:
                continue
            parts = []
            pa = parts.append
            srn = str(rn)
            for ci, v in enumerate(row):
                if v is None:
                    continue
                cn = ci + 1
                if cn < ncl:
                    ref = letters[cn] + srn
                else:
                    if cn > MAX_COLS:
                        raise ValueError("列数超过 16384（%s 第 %d 行）" % (sh.name, rn))
                    ref = cl(cn) + srn
                t = type(v)
                style = hdr_style if rn == 1 else 0
                formula = None
                inline = False
                if t is XlsxCell:
                    cobj = v
                    v = cobj.value
                    t = type(v)
                    formula = cobj.formula
                    inline = cobj.inline
                    if cobj.style is not None or cobj.num_fmt:
                        style = styles.resolve(cobj.style, cobj.num_fmt)
                    if v is None and formula is None:
                        if style:
                            pa('<c r="%s" s="%d"/>' % (ref, style))
                            cells += 1
                            max_col = max(max_col, cn)
                        continue
                sattr = ' s="%d"' % style if style else ""
                fxml = ""
                if formula is not None:
                    fx = _clean(formula)
                    fxml = "<f>%s</f>" % _esc(fx)
                    add_text("=" + fx)
                    if v is None:
                        uncached = True
                        pa('<c r="%s"%s>%s</c>' % (ref, sattr, fxml))
                        cells += 1
                        max_col = max(max_col, cn)
                        continue
                if t is str or isinstance(v, str):
                    s = _clean(v)
                    if len(s) > MAX_CELL_CHARS:
                        raise ValueError("单元格文本超过 32767 字符: %s!%s" % (sh.name, ref))
                    if formula is not None:
                        pa('<c r="%s"%s t="str">%s<v>%s</v></c>' % (ref, sattr, fxml, _esc(s)))
                        add_text(s)
                    elif use_sst and not inline:
                        k = sst.get(s)
                        if k is None:
                            k = len(sst_list)
                            sst[s] = k
                            sst_list.append(s)
                            add_text(s)
                        sst_count[0] += 1
                        pa('<c r="%s"%s t="s"><v>%d</v></c>' % (ref, sattr, k))
                    else:
                        pa('<c r="%s"%s t="inlineStr"><is>%s</is></c>' % (ref, sattr, _t_elem(s)))
                        add_text(s)
                elif t is bool:
                    pa('<c r="%s"%s t="b">%s<v>%d</v></c>' % (ref, sattr, fxml, 1 if v else 0))
                    add_text("TRUE" if v else "FALSE")
                elif t is int or t is float or isinstance(v, (int, float, _decimal.Decimal)):
                    if isinstance(v, int) and abs(v) >= 10 ** 15:
                        # 超过 Excel 15 位精度：按文本写，避免失真
                        s = str(v)
                        if use_sst and not inline and formula is None:
                            k = sst.get(s)
                            if k is None:
                                k = len(sst_list)
                                sst[s] = k
                                sst_list.append(s)
                            sst_count[0] += 1
                            pa('<c r="%s"%s t="s"><v>%d</v></c>' % (ref, sattr, k))
                        elif formula is not None:
                            pa('<c r="%s"%s t="str">%s<v>%s</v></c>' % (ref, sattr, fxml, s))
                        else:
                            pa('<c r="%s"%s t="inlineStr"><is><t>%s</t></is></c>' % (ref, sattr, s))
                        add_text(s)
                    else:
                        ns = str(v) if t is int else _num_str(v)
                        pa('<c r="%s"%s>%s<v>%s</v></c>' % (ref, sattr, fxml, ns))
                        key = (ns, style)
                        if key not in num_seen:
                            num_seen.add(key)
                            if not style:
                                disp = _general_display(v)
                            else:
                                fi = fmt_info.get(style)
                                if fi is None:
                                    code = styles.fmt_of(style)
                                    fi = fmt_info[style] = (code, _is_date_fmt(code))
                                if fi[1]:
                                    disp = _fmt_datetime(serial_to_datetime(float(v)), fi[0])
                                else:
                                    disp = _num_display(v, fi[0])
                            add_text(disp)
                            if disp != ns:
                                add_text(ns)
                elif isinstance(v, (_dt.date, _dt.time)):
                    if not style or not _is_date_fmt(styles.fmt_of(style)):
                        base = (time_style if isinstance(v, _dt.time) else
                                dt_style if isinstance(v, _dt.datetime) else date_style)
                        if style:
                            # 保留表头 / 显式样式的字体等，只换数字格式
                            xf = list(styles.xfs[style])
                            xf[0] = styles.xfs[base][0]
                            xf = tuple(xf)
                            if xf not in styles.xf_index:
                                styles.xf_index[xf] = len(styles.xfs)
                                styles.xfs.append(xf)
                            style = styles.xf_index[xf]
                        else:
                            style = base
                        sattr = ' s="%d"' % style
                    dkey = (v, style)
                    hit = date_cache.get(dkey)
                    if hit is None:
                        try:
                            hit = _num_str(excel_serial(v))
                        except ValueError:
                            hit = False
                        else:
                            dv = v if isinstance(v, _dt.datetime) else (
                                _dt.datetime.combine(v, _dt.time()) if isinstance(v, _dt.date)
                                else _dt.datetime.combine(_dt.date(1900, 1, 1), v))
                            add_text(_fmt_datetime(dv, styles.fmt_of(style)))
                        date_cache[dkey] = hit
                    if hit is False:
                        s = v.isoformat()
                        pa('<c r="%s" t="inlineStr"><is>%s</is></c>' % (ref, _t_elem(s)))
                        add_text(s)
                    else:
                        pa('<c r="%s"%s>%s<v>%s</v></c>' % (ref, sattr, fxml, hit))
                else:
                    raise TypeError("不支持的单元格值类型 %s（%s!%s）" % (type(v).__name__, sh.name, ref))
                cells += 1
                if cn > max_col:
                    max_col = cn
            if parts:
                emit_empty_rows(rn)
                if sp_i < len(special_rows) and special_rows[sp_i] == rn:
                    sp_i += 1
                ap('<row r="%d"%s>%s</row>' % (rn, self._row_attrs(rn, hidden_rows, row_heights), "".join(parts)))
                max_row = rn
        emit_empty_rows(MAX_ROWS + 1)

        # 维度：数据范围（与 Excel 一致，不含空的隐藏行）
        if max_row:
            min_row = next(i + 1 for i, r in enumerate(sh.rows) if r and any(x is not None for x in r))
            min_col = min((next((ci + 1 for ci, x in enumerate(r) if x is not None), MAX_COLS)
                           for r in sh.rows if r), default=1)
            a = cell_ref(min_row, min_col)
            b = cell_ref(max_row, max_col)
            dim = a if a == b else a + ":" + b
        else:
            dim = "A1"

        out = [XML_DECL, '<worksheet xmlns="%s" xmlns:r="%s">' % (NS_MAIN, NS_R)]
        sp = []
        if macro:
            sp.append(' codeName="Sheet%d"' % (idx + 1))
        if sh.tab_color or macro:
            out.append("<sheetPr%s>%s</sheetPr>" % ("".join(sp),
                                                    '<tabColor rgb="%s"/>' % sh.tab_color if sh.tab_color else ""))
        out.append('<dimension ref="%s"/>' % dim)
        out.append('<sheetViews><sheetView%s workbookViewId="0">%s</sheetView></sheetViews>'
                   % (' tabSelected="1"' if selected else "", self._pane_xml(sh.freeze)))
        out.append('<sheetFormatPr defaultRowHeight="15"/>')
        cols_xml = self._cols_xml(sh, self._auto_widths(sh) if sh.auto_width else {})
        if cols_xml:
            out.append(cols_xml)
        out.append("<sheetData>")
        out.extend(rows_xml)
        out.append("</sheetData>")
        if sh.merges:
            out.append('<mergeCells count="%d">' % len(sh.merges))
            for r1, c1, r2, c2 in sh.merges:
                out.append('<mergeCell ref="%s:%s"/>' % (cell_ref(r1, c1), cell_ref(r2, c2)))
            out.append("</mergeCells>")
        if sh.hyperlinks:
            out.append("<hyperlinks>")
            for ref in sorted(sh.hyperlinks, key=lambda x: parse_cell_ref(x)):
                target, tip = sh.hyperlinks[ref]
                target = _clean(target)
                add_text(target)
                if target.startswith("\\\\"):
                    # UNC 路径：与 Excel 一致写成 file:///\\host\share（关系目标须为 URI）
                    target = "file:///" + target
                    add_text(target)
                rid = rels.add(_opc.RT_HYPERLINK, target, external=True)
                if tip:
                    add_text(_clean(tip))
                out.append('<hyperlink ref="%s" r:id="%s"%s/>' % (
                    ref, rid, ' tooltip="%s"' % _esc_attr(_clean(tip)) if tip else ""))
            out.append("</hyperlinks>")
        out.append('<pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/>')
        out.append("</worksheet>")
        info = {"rows": max_row, "cols": max_col, "cells": cells, "dimension": dim,
                "merges": len(sh.merges), "comments": len(sh.comments),
                "hidden_rows": sorted(hidden_rows), "hidden_cols": sorted(sh.hidden_cols),
                "uncached_formula": uncached}
        return "".join(out), info

    @staticmethod
    def _row_attrs(rn: int, hidden_rows: set, row_heights: dict) -> str:
        a = ""
        if rn in row_heights:
            a += ' ht="%s" customHeight="1"' % _num_str(row_heights[rn])
        if rn in hidden_rows:
            a += ' hidden="1"'
        return a

    @staticmethod
    def _pane_xml(freeze: Optional[str]) -> str:
        if not freeze:
            return ""
        r, c = parse_cell_ref(freeze)
        xs, ys = c - 1, r - 1
        if xs and ys:
            return ('<pane xSplit="%d" ySplit="%d" topLeftCell="%s" activePane="bottomRight" state="frozen"/>'
                    '<selection pane="topRight"/><selection pane="bottomLeft"/>'
                    '<selection pane="bottomRight" activeCell="%s" sqref="%s"/>' % (xs, ys, freeze, freeze, freeze))
        if ys:
            return ('<pane ySplit="%d" topLeftCell="%s" activePane="bottomLeft" state="frozen"/>'
                    '<selection pane="bottomLeft" activeCell="%s" sqref="%s"/>' % (ys, freeze, freeze, freeze))
        return ('<pane xSplit="%d" topLeftCell="%s" activePane="topRight" state="frozen"/>'
                '<selection pane="topRight" activeCell="%s" sqref="%s"/>' % (xs, freeze, freeze, freeze))

    @staticmethod
    def _auto_widths(sh: XlsxSheet, sample: int = 2000) -> dict:
        """估算未显式设置列宽的列宽（Excel 字符单位）。"""
        span_start = {(r1, c1) for r1, c1, r2, c2 in sh.merges if c2 > c1}
        best: dict = {}
        for ri, row in enumerate(sh.rows[:sample]):
            for ci, v in enumerate(row or ()):
                if v is None:
                    continue
                if type(v) is XlsxCell:
                    if v.style and "wrap" in str(v.style):
                        continue
                    v = v.value
                    if v is None:
                        continue
                if (ri + 1, ci + 1) in span_start:
                    continue
                if isinstance(v, str):
                    line = max(v.split("\n"), key=len) if "\n" in v else v
                    if len(line) > 200:
                        line = line[:200]
                    w = len(line) + sum(1 for ch in line if ord(ch) >= 0x2E80)
                elif isinstance(v, bool):
                    w = 5
                elif isinstance(v, _dt.datetime):
                    w = 19
                elif isinstance(v, _dt.date):
                    w = 10
                elif isinstance(v, _dt.time):
                    w = 8
                elif isinstance(v, (int, float, _decimal.Decimal)):
                    w = min(len(_general_display(v)) + 2, 14)
                else:
                    continue
                if ri == 0 and sh.header:
                    w += 2   # 表头加粗略宽
                if w > best.get(ci + 1, 0):
                    best[ci + 1] = w
        out = {}
        for c, w in best.items():
            if c in sh.col_widths:
                continue
            width = min(w * 1.1 + 1.5, 80.0)
            if width > 9.140625:
                out[c] = round(width * 4) / 4
        return out

    @staticmethod
    def _cols_xml(sh: XlsxSheet, auto: Optional[dict] = None) -> str:
        auto = auto or {}
        keys = sorted(set(sh.col_widths) | sh.hidden_cols | set(auto))
        if not keys:
            return ""
        specs = [(k, sh.col_widths.get(k, auto.get(k)), k in sh.hidden_cols) for k in keys]
        groups = []
        for k, w, h in specs:
            if groups and groups[-1][1] == k - 1 and groups[-1][2] == w and groups[-1][3] == h:
                groups[-1][1] = k
            else:
                groups.append([k, k, w, h])
        out = ["<cols>"]
        for a, b, w, h in groups:
            attrs = 'min="%d" max="%d" width="%s"' % (a, b, _num_str(w if w is not None else 9.140625))
            if h:
                attrs += ' hidden="1"'
            if w is not None:
                attrs += ' customWidth="1"'
            out.append("<col %s/>" % attrs)
        out.append("</cols>")
        return "".join(out)

    def _comments_xml(self, sh: XlsxSheet, no: int, add_text) -> tuple:
        default_author = self.props.get("creator") or ""
        authors: list = []
        items = []
        for ref in sorted(sh.comments, key=lambda x: parse_cell_ref(x)):
            a, t, vis = sh.comments[ref]
            a = _clean(a if a is not None else default_author)
            t = _clean(t)
            if a not in authors:
                authors.append(a)
            items.append((ref, authors.index(a), a, t, vis))
        out = [XML_DECL, '<comments xmlns="%s"><authors>' % NS_MAIN]
        out.extend("<author>%s</author>" % _esc(a) for a in authors)
        out.append("</authors><commentList>")
        rpr = '<rPr><sz val="9"/><color indexed="81"/><rFont val="Tahoma"/><family val="2"/></rPr>'
        rpr_b = '<rPr><b/><sz val="9"/><color indexed="81"/><rFont val="Tahoma"/><family val="2"/></rPr>'
        for ref, aid, a, t, vis in items:
            add_text(a)
            add_text(t)
            body = []
            if a:
                # 与 Excel 一致：第一段加粗"作者:"，正文另起一行
                body.append("<r>%s%s</r>" % (rpr_b, _t_elem(a + ":")))
                body.append("<r>%s%s</r>" % (rpr, _t_elem("\n" + t)))
            else:
                body.append("<r>%s%s</r>" % (rpr, _t_elem(t)))
            out.append('<comment ref="%s" authorId="%d"><text>%s</text></comment>' % (ref, aid, "".join(body)))
        out.append("</commentList></comments>")

        vml = [_VML_HEAD % no]
        for i, (ref, aid, a, t, vis) in enumerate(items):
            r, c = parse_cell_ref(ref)
            r0, c0 = r - 1, c - 1
            anchor = "%d, 15, %d, %d, %d, 15, %d, %d" % (c0 + 1, max(r0 - 1, 0), 10 if r0 else 2,
                                                         c0 + 3, max(r0 - 1, 0) + 4, 4 if r0 else 16)
            vis_xml = "   <x:Visible/>\r\n" if vis else ""
            vml.append(_VML_SHAPE % (1024 * no + 1 + i, 48.0 * (c0 + 1) + 11.25,
                                     max(15.0 * (r0 - 1), 0) + 1.5, i + 1,
                                     "visible" if vis else "hidden", anchor, r0, c0, vis_xml))
        vml.append("</xml>")
        return "".join(out), "".join(vml)

    def _workbook_xml(self, sheet_rids: list, active: int, first_visible: int, macro: bool, add_text,
                      full_calc: bool = False) -> str:
        out = [XML_DECL, '<workbook xmlns="%s" xmlns:r="%s">' % (NS_MAIN, NS_R),
               '<fileVersion appName="xl" lastEdited="7" lowestEdited="7" rupBuild="27328"/>',
               '<workbookPr%s defaultThemeVersion="166925"/>' % (' codeName="ThisWorkbook"' if macro else "")]
        fs = ' firstSheet="%d"' % first_visible if first_visible else ""
        at = ' activeTab="%d"' % active if active else ""
        out.append('<bookViews><workbookView xWindow="0" yWindow="0" windowWidth="28800" windowHeight="12300"%s%s/>'
                   '</bookViews>' % (fs, at))
        out.append("<sheets>")
        for i, (sh, rid) in enumerate(zip(self.sheets, sheet_rids)):
            st = ' state="%s"' % sh.state if sh.state != "visible" else ""
            out.append('<sheet name="%s" sheetId="%d"%s r:id="%s"/>' % (_esc_attr(sh.name), i + 1, st, rid))
        out.append("</sheets>")
        if self.names:
            out.append("<definedNames>")
            items = []
            for name, ref, local, hidden, comment in self.names:
                li = self._local_index(local)
                items.append((name.upper(), -1 if li is None else li, name, ref, li, hidden, comment))
            for _, _, name, ref, li, hidden, comment in sorted(items, key=lambda x: (x[0], x[1])):
                attrs = 'name="%s"' % _esc_attr(name)
                if comment:
                    attrs += ' comment="%s"' % _esc_attr(_clean(comment))
                    add_text(_clean(comment))
                if li is not None:
                    attrs += ' localSheetId="%d"' % li
                if hidden:
                    attrs += ' hidden="1"'
                ref = _clean(ref)
                out.append("<definedName %s>%s</definedName>" % (attrs, _esc(ref)))
                add_text(name)
                add_text(ref)
            out.append("</definedNames>")
        out.append('<calcPr calcId="191029"%s/>' % (' fullCalcOnLoad="1"' if full_calc else ""))
        out.append("</workbook>")
        return "".join(out)

    def _heading_pairs_xml(self, add_text) -> str:
        zh = self.heading_lang == "zh"
        ws_label = "工作表" if zh else "Worksheets"
        nm_label = "命名范围" if zh else "Named Ranges"
        titles = [s.name for s in self.sheets]
        named = []
        for name, ref, local, hidden, comment in sorted(self.names, key=lambda x: x[0].upper()):
            if hidden or name.startswith("_xlnm."):
                continue
            li = self._local_index(local)
            named.append(name if li is None else "%s!%s" % (quote_sheet_name(self.sheets[li].name), name))
        pairs = [(ws_label, len(titles))]
        if named:
            pairs.append((nm_label, len(named)))
        add_text(ws_label)
        out = ['<HeadingPairs><vt:vector size="%d" baseType="variant">' % (2 * len(pairs))]
        for label, cnt in pairs:
            out.append("<vt:variant><vt:lpstr>%s</vt:lpstr></vt:variant><vt:variant><vt:i4>%d</vt:i4></vt:variant>"
                       % (_esc(label), cnt))
        out.append("</vt:vector></HeadingPairs>")
        allt = titles + named
        out.append('<TitlesOfParts><vt:vector size="%d" baseType="lpstr">' % len(allt))
        out.extend("<vt:lpstr>%s</vt:lpstr>" % _esc(t) for t in allt)
        out.append("</vt:vector></TitlesOfParts>")
        if named:
            add_text(nm_label)
            for t in named:
                add_text(t)
        return "".join(out)

    def _custom_xml(self, add_text) -> str:
        out = [XML_DECL, '<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" '
                         'xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">']
        for pid, (k, v) in enumerate(self.custom_props.items(), 2):
            k = _clean(str(k))
            if isinstance(v, bool):
                val = "<vt:bool>%s</vt:bool>" % ("true" if v else "false")
                add_text("true" if v else "false")
            elif isinstance(v, int):
                val = "<vt:i4>%d</vt:i4>" % v if -2 ** 31 <= v < 2 ** 31 else "<vt:lpwstr>%d</vt:lpwstr>" % v
                add_text(str(v))
            elif isinstance(v, float):
                val = "<vt:r8>%s</vt:r8>" % repr(v)
                add_text(repr(v))
            elif isinstance(v, _dt.datetime):
                val = "<vt:filetime>%s</vt:filetime>" % w3cdtf(v)
                add_text(w3cdtf(v))
            else:
                s = _clean(str(v))
                val = "<vt:lpwstr>%s</vt:lpwstr>" % _esc(s)
                add_text(s)
            add_text(k)
            out.append('<property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="%d" name="%s">%s</property>'
                       % (pid, _esc_attr(k), val))
        out.append("</Properties>")
        return "".join(out)


# ---------------------------------------------------------------------------
# 便捷函数
# ---------------------------------------------------------------------------
def make_xlsx(sheets: Sequence[dict], *, defined_names: Iterable = (), properties: Optional[dict] = None,
              macro: bool = False, template: bool = False, active: Union[int, str, None] = None,
              dt: Optional[_dt.datetime] = None, shared_strings: bool = True, heading_lang: str = "zh",
              font_name: str = "Calibri", path=None, vba_bin: Optional[bytes] = None,
              vba_module_code: Optional[str] = None) -> Artifact:
    """一次调用生成工作簿。

    sheets         工作表描述列表，每项是 XlsxBuilder.add_sheet 的关键字参数字典，必须含 "name"，
                   如 {"name": "台账", "rows": [...], "state": "hidden", "merges": ["A1:C1"]}。
    defined_names  定义名称：(name, ref) / (name, ref, local_sheet) / (name, ref, local_sheet, hidden) 元组，
                   或 define_name 的关键字参数字典。
    properties     XlsxBuilder.properties 的关键字参数字典（title / creator / company / custom ……）。
    macro          True 生成 xlsm。template True 生成 xltx / xltm。active 激活表（索引或名称）。
    dt / shared_strings / heading_lang / font_name  同 XlsxBuilder。
    path           给出时同时写盘。vba_bin / vba_module_code 同 XlsxBuilder.build。
    返回 Artifact。
    """
    b = XlsxBuilder(dt=dt, shared_strings=shared_strings, heading_lang=heading_lang, font_name=font_name)
    if properties:
        b.properties(**properties)
    for sd in sheets:
        sd = dict(sd)
        name = sd.pop("name")
        rows = sd.pop("rows", ())
        state = sd.pop("state", "visible")
        if "comment_author" not in sd and properties and properties.get("creator"):
            sd["comment_author"] = properties["creator"]
        b.add_sheet(name, rows, state, **sd)
    for dn in defined_names:
        if isinstance(dn, dict):
            b.define_name(**dn)
        else:
            b.define_name(*dn)
    if active is not None:
        b.set_active(active)
    return b.build(macro=macro, template=template, path=path, vba_bin=vba_bin, vba_module_code=vba_module_code)
