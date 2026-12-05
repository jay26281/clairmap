"""RTF 1.9 写入器（纯 ASCII 输出，中文用 \\uN? 转义）。

文件头：{\\rtf1\\ansi\\ansicpg936\\deff0\\deflang1033\\deflangfe2052
  {\\fonttbl{\\f0\\fnil\\fcharset134\\fprq2 \\'cb\\'ce\\'cc\\'e5{\\*\\falt SimSun};}...}   字体表（宋体，GBK 十六进制转义）
  {\\colortbl;...}{\\stylesheet{...}}{\\info{\\title}{\\author}{\\company}{\\creatim\\yr..}...}
正文：\\pard 段落、{\\b ..} 粗体、{\\i ..} 斜体、{\\ul ..} 下划线、{\\v ..} 隐藏文字，
      表格 \\trowd ... \\cellx ... \\pard\\intbl 文字\\cell ... \\row，页眉页脚 {\\header ..}{\\footer ..}，
      批注 {\\*\\atnid ..}{\\*\\atnauthor ..}\\chatn{\\*\\annotation ..}。
非 ASCII 字符一律写成 \\uN?（\\uc1，N 为 UTF-16 码元的有符号 16 位十进制，大于 32767 时减 65536；
BMP 以外字符写成两个代理码元），? 为不支持 Unicode 的阅读器显示的替代字符。
"""
from __future__ import annotations

import datetime as _dt
from typing import Iterable, Optional, Sequence

from .common import Artifact, DEFAULT_DT, TEST_MARKER_LINE, save

__all__ = ["make_rtf", "rtf_escape", "rtf_font_name"]


def rtf_escape(s: str) -> str:
    """把文本转成 RTF 正文：转义 \\ { }，\\t→\\tab，\\n→\\line，非 ASCII→\\uN?（有符号 16 位）。"""
    out = []
    for ch in str(s):
        o = ord(ch)
        if ch in "\\{}":
            out.append("\\" + ch)
        elif ch == "\t":
            out.append("\\tab ")
        elif ch == "\n":
            out.append("\\line ")
        elif ch == "\r":
            continue
        elif 0x20 <= o < 0x7F:
            out.append(ch)
        elif o < 0x20 or o == 0x7F:
            continue
        else:
            b = ch.encode("utf-16-le")
            for i in range(0, len(b), 2):
                u = b[i] | (b[i + 1] << 8)
                out.append("\\u%d?" % (u - 65536 if u > 32767 else u))
    return "".join(out)


def rtf_font_name(name: str, charset_codec: str = "gbk") -> str:
    """字体表里的字体名：ASCII 原样，其余按代码页（默认 GBK/936）写成 \\'hh 转义。"""
    out = []
    for ch in name:
        if 0x20 <= ord(ch) < 0x7F and ch not in "\\{};":
            out.append(ch)
        else:
            out.append("".join("\\'%02x" % b for b in ch.encode(charset_codec)))
    return "".join(out)


def _rtf_time(word: str, dt: _dt.datetime) -> str:
    return "{\\%s\\yr%d\\mo%d\\dy%d\\hr%d\\min%d\\sec%d}" % (word, dt.year, dt.month, dt.day, dt.hour, dt.minute,
                                                         dt.second)


class _Texts(list):
    def add(self, s) -> None:
        if s is None:
            return
        s = str(s)
        if s.strip() and s not in self:
            self.append(s)


def _runs(block: dict) -> list:
    runs = block.get("runs")
    if runs is None:
        runs = [block.get("text", "")]
    out = []
    for r in runs:
        if isinstance(r, str):
            out.append((r, {}))
        elif isinstance(r, dict):
            d = dict(r)
            out.append((str(d.pop("text", "")), d))
        else:
            out.append((str(r[0]), dict(r[1] or {})))
    return out


def _fmt_run(text: str, fmt: dict) -> str:
    codes = ""
    if fmt.get("bold"):
        codes += "\\b"
    if fmt.get("italic"):
        codes += "\\i"
    if fmt.get("underline"):
        codes += "\\ul"
    if fmt.get("hidden"):
        codes += "\\v"
    if not codes:
        return rtf_escape(text)
    return "{%s %s}" % (codes, rtf_escape(text))


def make_rtf(blocks: Iterable, *, title: str = "", subject: str = "", author: str = "", operator: str = "",
             company: str = "", manager: str = "", category: str = "", keywords: str = "", comment: str = "",
             created: Optional[_dt.datetime] = None, modified: Optional[_dt.datetime] = None,
             info: bool = True, header: Optional[str] = None, footer: Optional[str] = None,
             font: str = "宋体", heading_font: str = "黑体", font_size_pt: float = 10.5,
             page: str = "A4", marker: bool = True, path=None) -> Artifact:
    """生成 RTF 文档（.rtf）。

    参数：
      blocks    正文块列表，每项为：
                - str                                        普通段落（\\n 写成 \\line 软回车）
                - {"type": "heading", "text": str, "level": 1~3}    标题（样式 \\s1..\\s3，黑体加粗）
                - {"type": "paragraph", "text": str 或 "runs": [...], "bold": bool, "hidden": bool,
                   "align": "left"|"center"|"right", "comment": {"author", "initials", "text"} 或 str}
                  runs 每项为 str、(文字, {"bold","italic","underline","hidden"}) 或 {"text":..., ...}；
                  hidden=True 时整段（含段落标记）为隐藏文字 \\v；comment 写成 Word 批注
                  （\\atnid/\\atnauthor/\\chatn/\\annotation）。
                - {"type": "hidden", "text": str}            隐藏段落
                - {"type": "table", "rows": [[单元格, ...], ...], "widths": [缇, ...], "header": bool(默认 True)}
                  简单表格（\\trowd、单线边框、\\cellx 右边界、\\intbl、\\cell、\\row；首行加 \\trhdr 并加粗）
                - {"type": "page_break"}                     分页（\\page）
      title/subject/author/operator/company/manager/category/keywords/comment
                \\info 组的 \\title、\\subject、\\author、\\operator（最后修改人，默认同 author）、\\company、
                \\manager、\\category、\\keywords、\\doccomm
      created / modified   \\creatim / \\revtim（默认 DEFAULT_DT）
      info      False 时不写 \\info 组
      header / footer      页眉 / 页脚文字
      font / heading_font  正文 / 标题字体（字体表 \\fcharset134，名称按 GBK 转义）
      font_size_pt         正文字号（磅）
      page      "A4"（11906×16838 缇）或 "Letter"
      marker    True 时文末加测试标记段落，并在 \\doccomm 追加标记
      path      给出时同时写盘

    返回：Artifact(ext="rtf")，texts 含所有正文、表格、隐藏文字、批注、页眉页脚与 \\info 属性值。
    """
    created = created or DEFAULT_DT
    modified = modified or created
    texts = _Texts()
    fs = int(round(font_size_pt * 2))
    pw, ph = (11906, 16838) if page.upper() == "A4" else (12240, 15840)
    margl = margr = 1800
    usable = pw - margl - margr
    head = ["{\\rtf1\\ansi\\ansicpg936\\deff0\\deflang1033\\deflangfe2052\\uc1",
            "{\\fonttbl{\\f0\\fnil\\fcharset134\\fprq2 %s;}{\\f1\\fswiss\\fcharset0\\fprq2 Arial;}"
            "{\\f2\\fnil\\fcharset134\\fprq2 %s;}}" % (rtf_font_name(font), rtf_font_name(heading_font)),
            "{\\colortbl;\\red0\\green0\\blue0;\\red128\\green128\\blue128;}",
            "{\\stylesheet{\\ql\\f0\\fs%d\\snext0 Normal;}"
            "{\\s1\\ql\\keepn\\sb240\\sa120\\outlinelevel0\\b\\f2\\fs32\\sbasedon0\\snext0 heading 1;}"
            "{\\s2\\ql\\keepn\\sb200\\sa100\\outlinelevel1\\b\\f2\\fs28\\sbasedon0\\snext0 heading 2;}"
            "{\\s3\\ql\\keepn\\sb160\\sa80\\outlinelevel2\\b\\f2\\fs24\\sbasedon0\\snext0 heading 3;}}" % fs]
    doccomm = comment
    if marker and TEST_MARKER_LINE not in (doccomm or ""):
        doccomm = (doccomm + " " if doccomm else "") + TEST_MARKER_LINE
    if info:
        inf = ["{\\info"]
        for word, val in (("title", title), ("subject", subject), ("author", author), ("manager", manager),
                          ("company", company), ("operator", operator or author), ("category", category),
                          ("keywords", keywords), ("doccomm", doccomm)):
            if val:
                inf.append("{\\%s %s}" % (word, rtf_escape(val)))
                texts.add(val)
        inf.append(_rtf_time("creatim", created))
        inf.append(_rtf_time("revtim", modified))
        inf.append("{\\version1}{\\edmins0}}")
        head.append("".join(inf))
    head.append("\\paperw%d\\paperh%d\\margl%d\\margr%d\\margt1440\\margb1440\\gutter0\\viewkind1\\viewscale100"
                % (pw, ph, margl, margr))
    head.append("\\sectd\\pgwsxn%d\\pghsxn%d" % (pw, ph))
    if header:
        texts.add(header)
        head.append("{\\header\\pard\\plain\\qc\\f0\\fs18 %s\\par}" % rtf_escape(header))
    if footer:
        texts.add(footer)
        head.append("{\\footer\\pard\\plain\\qc\\f0\\fs18 %s\\par}" % rtf_escape(footer))

    body = []
    blocks = list(blocks)
    if marker:
        blocks.append(TEST_MARKER_LINE)
    for b in blocks:
        if isinstance(b, str):
            b = {"type": "paragraph", "text": b}
        typ = b.get("type", "paragraph")
        if typ == "page_break":
            body.append("\\page\n")
            continue
        if typ == "heading":
            lvl = max(1, min(3, int(b.get("level", 1))))
            sz = {1: 32, 2: 28, 3: 24}[lvl]
            t = str(b.get("text", ""))
            texts.add(t)
            body.append("\\pard\\plain\\s%d\\ql\\keepn\\sb240\\sa120\\outlinelevel%d\\b\\f2\\fs%d %s\\par\n"
                        % (lvl, lvl - 1, sz, rtf_escape(t)))
            continue
        if typ == "table":
            rows = [list(r) for r in b.get("rows", [])]
            if not rows:
                continue
            ncols = max(len(r) for r in rows)
            widths = list(b.get("widths") or [])
            if len(widths) < ncols:
                rest = ncols - len(widths)
                each = max(600, (usable - sum(widths)) // rest) if usable > sum(widths) else 1500
                widths += [each] * rest
            hdr = b.get("header", True)
            for ri, r in enumerate(rows):
                defs = ["\\trowd\\trgaph108\\trleft0\\trqc" + ("\\trhdr" if hdr and ri == 0 else "")]
                x = 0
                for ci in range(ncols):
                    x += int(widths[ci])
                    defs.append("\\clvertalc\\clbrdrt\\brdrs\\brdrw10\\clbrdrl\\brdrs\\brdrw10"
                                "\\clbrdrb\\brdrs\\brdrw10\\clbrdrr\\brdrs\\brdrw10\\cellx%d" % x)
                cells = []
                for ci in range(ncols):
                    v = r[ci] if ci < len(r) else ""
                    v = "" if v is None else str(v)
                    texts.add(v)
                    t = rtf_escape(v)
                    if hdr and ri == 0:
                        t = "{\\b %s}" % t
                    cells.append("\\pard\\plain\\intbl\\ql\\f0\\fs%d %s\\cell" % (fs, t))
                body.append("".join(defs) + "\n" + "\n".join(cells) + "\n" + "".join(defs) + "\\row\n")
            body.append("\\pard\\plain\n")
            continue
        hidden = bool(b.get("hidden")) or typ == "hidden"
        align = {"center": "\\qc", "right": "\\qr"}.get(b.get("align", "left"), "\\ql")
        pre = "\\pard\\plain%s\\f0\\fs%d" % (align, fs)
        if b.get("bold"):
            pre += "\\b"
        if hidden:
            pre += "\\v"
        inner = []
        cm = b.get("comment")
        if cm:
            for c in (cm if isinstance(cm, list) else [cm]):
                if isinstance(c, str):
                    c = {"text": c}
                au = str(c.get("author", ""))
                ini = str(c.get("initials") or (au[:2] if au else "A"))
                ct = str(c.get("text", ""))
                texts.add(au)
                texts.add(ct)
                inner.append("{\\*\\atnid %s}{\\*\\atnauthor %s}\\chatn{\\*\\annotation\\pard\\plain\\f0\\fs%d %s}"
                             % (rtf_escape(ini), rtf_escape(au), fs, rtf_escape(ct)))
        for t, fmt in _runs(b):
            texts.add(t)
            inner.append(_fmt_run(t, fmt))
        body.append("%s %s\\par\n" % (pre, "".join(inner)))
    doc = "\n".join(head) + "\n" + "".join(body) + "}\n"
    data = doc.encode("ascii")
    art = Artifact(data=data, texts=list(texts), ext="rtf", meta={"codepage": 936})
    save(art, path)
    return art
