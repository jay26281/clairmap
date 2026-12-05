"""OFD（GB/T 33190-2016《电子文件存储与交换格式 版式文档》）最小合法包写入器。

包结构（zip）：
  OFD.xml                              ofd:OFD DocType="OFD" Version="1.0"：DocBody/DocInfo + DocRoot
  Doc_0/Document.xml                   ofd:Document：CommonData（MaxUnitID、PageArea/PhysicalBox、PublicRes）+ Pages
  Doc_0/PublicRes.xml                  ofd:Res：Fonts/Font（FontName、FamilyName，如 宋体）
  Doc_0/Pages/Page_N/Content.xml       ofd:Page：Area + Content/Layer/TextObject/TextCode（N 从 0 开始）

坐标单位为毫米，原点在页面左上角，y 向下。每行文字一个 TextObject：
  Boundary="x y w h"（行外框），Font=字体 ID，Size=字号（毫米），
  TextCode X="0" Y=基线相对外框的偏移，DeltaX=相邻字符间距（n 个字符给 n-1 个值，
  连续相同值用 "g 个数 值" 压缩写法）。字宽按“全角字符 = 1 个字号，半角字符 = 0.5 个字号”估算。
全文档 ID（字体、页、图层、文字对象）唯一且从 1 递增，Document.xml 的 MaxUnitID 等于最大 ID。
命名空间 http://www.ofdspec.org/2016，统一用 ofd: 前缀。
"""
from __future__ import annotations

import datetime as _dt
import hashlib
import unicodedata
from typing import Any, Iterable, Optional, Sequence

from .common import Artifact, DEFAULT_DT, TEST_MARKER, TEST_MARKER_LINE, ZipBuilder, save, xml_attr, xml_escape

__all__ = ["make_ofd", "NS_OFD", "char_advance", "format_delta_x"]

NS_OFD = "http://www.ofdspec.org/2016"
_DECL = '<?xml version="1.0" encoding="UTF-8"?>\n'

PT = 25.4 / 72.0  # 1 磅 = 0.3528 毫米


def _num(v: float) -> str:
    s = ("%.4f" % float(v)).rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


def char_advance(ch: str, size: float) -> float:
    """估算字符步进宽度（毫米）：东亚全角/宽字符为 size，其他为 size*0.5。"""
    if unicodedata.east_asian_width(ch) in ("W", "F"):
        return size
    return size * 0.5


def format_delta_x(deltas: Sequence[float]) -> str:
    """把 DeltaX 数组写成字符串，连续相同的值压缩为 "g 个数 值"（GB/T 33190 7.7 节）。"""
    out = []
    i = 0
    n = len(deltas)
    while i < n:
        j = i
        while j < n and _num(deltas[j]) == _num(deltas[i]):
            j += 1
        cnt = j - i
        if cnt >= 2:
            out.append("g %d %s" % (cnt, _num(deltas[i])))
        else:
            out.append(_num(deltas[i]))
        i = j
    return " ".join(out)


def _is_word_char(ch: str) -> bool:
    return ch.isascii() and (ch.isalnum() or ch in "._-@#:/%+=!$&*~")


def _wrap(text: str, size: float, max_w: float) -> list:
    """按可用宽度折行。连续的 ASCII 词（字母数字及 ._-@#:/ 等，如 IP、手机号、口令）不会被拆开，
    除非它本身比一整行还宽。"""
    lines = []
    for raw in str(text).split("\n"):
        cur = ""
        w = 0.0
        i = 0
        n = len(raw)
        while i < n:
            ch = raw[i]
            if _is_word_char(ch):
                j = i
                while j < n and _is_word_char(raw[j]):
                    j += 1
                tok = raw[i:j]
            else:
                j = i + 1
                tok = ch
            tw = sum(char_advance(c, size) for c in tok)
            if cur and w + tw > max_w + 1e-9:
                lines.append(cur)
                cur, w = "", 0.0
                if tok == " ":
                    i = j
                    continue
            if tw > max_w + 1e-9:  # 单个超长词：逐字符硬折
                for c in tok:
                    a = char_advance(c, size)
                    if cur and w + a > max_w + 1e-9:
                        lines.append(cur)
                        cur, w = "", 0.0
                    cur += c
                    w += a
            else:
                cur += tok
                w += tw
            i = j
        lines.append(cur)
    return lines


def _norm_item(it: Any, default_size: float, default_font: str) -> dict:
    if isinstance(it, str):
        it = {"text": it}
    d = dict(it)
    d.setdefault("size", default_size)
    d.setdefault("font", default_font)
    d.setdefault("bold", False)
    d.setdefault("italic", False)
    d.setdefault("color", None)
    d.setdefault("align", "left")
    d["text"] = str(d.get("text", ""))
    return d


def make_ofd(pages: Optional[Sequence[Sequence]] = None, *, paragraphs: Optional[Iterable] = None,
             title: str = "", author: str = "", subject: str = "", abstract: str = "",
             keywords: Sequence[str] = (), creator: str = "fmtkit", creator_version: str = "0.1.0",
             doc_usage: str = "", custom_data: Optional[dict] = None, doc_id: Optional[str] = None,
             created: Optional[_dt.datetime] = None, modified: Optional[_dt.datetime] = None,
             page_size_mm: tuple = (210.0, 297.0), margins_mm: tuple = (25.0, 25.0, 25.0, 25.0),
             font_size_mm: float = 12 * PT, line_spacing: float = 1.6, default_font: str = "宋体",
             page_numbers: bool = True, marker: bool = True, path=None) -> Artifact:
    """生成 OFD 版式文档（.ofd）。

    参数（pages 与 paragraphs 二选一）：
      pages        显式分页：[[行, ...], ...]，每页一组行，每行一个 TextObject；行过长时自动折行，
                   超出页高的行继续排到新页。
      paragraphs   自动排版：[段落, ...]，依次折行排版、满页自动换页。
                   行 / 段落可以是 str，或 {"text": str, "size": 字号毫米, "font": 字体名, "bold": bool,
                   "italic": bool, "color": "R G B"（0~255）, "align": "left"|"center", "space_before": 毫米}。
      title/author/subject/abstract/keywords/doc_usage  DocInfo 对应元素（Title、Author、Subject、Abstract、
                   Keywords/Keyword、DocUsage）
      creator / creator_version  DocInfo 的 Creator / CreatorVersion
      custom_data  {名称: 值} 写成 DocInfo/CustomDatas/CustomData（总会附加 TestMarker）
      doc_id       DocInfo/DocID（32 位十六进制；默认由标题、作者、时间派生，确定性）
      created / modified  CreationDate / ModDate（xs:date，默认 DEFAULT_DT；modified 默认不写）
      page_size_mm 页面尺寸（宽, 高），写入 CommonData/PageArea/PhysicalBox
      margins_mm   页边距（上, 右, 下, 左）
      font_size_mm 默认字号（毫米，默认 12 磅 ≈ 4.2333mm）
      line_spacing 行距倍数
      default_font 默认字体（写入 PublicRes.xml 的 Font FontName / FamilyName）
      page_numbers True 时每页底部居中加“第 N 页 共 M 页”
      marker       True 时第一页底部加测试标记行，并在 CustomData 写 TestMarker
      path         给出时同时写盘

    返回：Artifact(ext="ofd")，texts 含所有 TextCode 文字（折行后的实际行）与 DocInfo 属性值；
          meta 含 pages（每页行文字列表）、paragraphs（折行前的原始段落）、max_unit_id、doc_id、fonts、page_count。
    注意：OFD 里每行是独立的 TextObject，跨行的字符串在抽取时会被拆开。折行不会拆开连续的 ASCII 词
    （IP、手机号、口令等），但中文埋设值可能被折到两行——需要整体出现的值请放在短行里。
    """
    if (pages is None) == (paragraphs is None):
        raise ValueError("pages 与 paragraphs 必须且只能给一个")
    created = created or DEFAULT_DT
    pw, ph = float(page_size_mm[0]), float(page_size_mm[1])
    mt, mr, mb, ml = (float(x) for x in margins_mm)
    max_w = pw - ml - mr
    bottom_limit = ph - mb
    texts: list = []

    def addt(s):
        s = str(s)
        if s.strip() and s not in texts:
            texts.append(s)

    # ---- 排版：得到 [[(item, line_text, y_top), ...], ...]
    laid: list = []
    src_paras: list = []
    cur: list = []
    y = mt

    def new_page():
        nonlocal cur, y
        laid.append(cur)
        cur = []
        y = mt

    def place(item: dict):
        nonlocal y
        size = float(item["size"])
        lh = size * line_spacing
        if item.get("space_before"):
            y += float(item["space_before"])
        src_paras.append(item["text"])
        for ln in _wrap(item["text"], size, max_w):
            addt(ln)
            if cur and y + lh > bottom_limit + 1e-9:
                new_page()
            cur.append((item, ln, y))
            y += lh

    if pages is not None:
        for pi, pg in enumerate(pages):
            for it in pg:
                place(_norm_item(it, font_size_mm, default_font))
            if pi != len(pages) - 1:
                new_page()
        laid.append(cur)
    else:
        for it in paragraphs:
            place(_norm_item(it, font_size_mm, default_font))
        laid.append(cur)
    if not laid:
        laid = [[]]

    # ---- 字体表
    fonts: list = [default_font]
    for pg in laid:
        for item, _ln, _y in pg:
            if item["font"] not in fonts:
                fonts.append(item["font"])
    next_id = 1
    font_ids = {}
    for f in fonts:
        font_ids[f] = next_id
        next_id += 1

    # ---- 页面
    npages = len(laid)
    page_entries = []
    page_xml = []
    meta_pages = []
    foot_size = 9 * PT
    for pi, pg in enumerate(laid):
        page_id = next_id
        next_id += 1
        layer_id = next_id
        next_id += 1
        objs = []
        lines_meta = []
        extra = []
        if marker and pi == 0:
            extra.append(({"text": TEST_MARKER_LINE, "size": foot_size, "font": default_font, "bold": False,
                           "italic": False, "color": "128 128 128", "align": "left"},
                          TEST_MARKER_LINE, ph - mb + 2.0))
            addt(TEST_MARKER_LINE)
        if page_numbers:
            pn = "第 %d 页 共 %d 页" % (pi + 1, npages)
            extra.append(({"text": pn, "size": foot_size, "font": default_font, "bold": False, "italic": False,
                           "color": None, "align": "center"}, pn, ph - mb + 8.0))
            addt(pn)
        for item, ln, ytop in list(pg) + extra:
            size = float(item["size"])
            adv = [char_advance(ch, size) for ch in ln]
            width = sum(adv) if adv else size
            x = ml
            if item.get("align") == "center":
                x = (pw - width) / 2.0
            lh = size * line_spacing
            h = size * 1.4
            boff = (lh - h) / 2.0
            oid = next_id
            next_id += 1
            attrs = ['ID="%d"' % oid, 'Boundary="%s %s %s %s"' % (_num(x), _num(ytop + boff), _num(width), _num(h)),
                     'Font="%d"' % font_ids[item["font"]], 'Size="%s"' % _num(size)]
            if item.get("bold"):
                attrs.append('Weight="700"')
            if item.get("italic"):
                attrs.append('Italic="true"')
            dx = format_delta_x(adv[:-1]) if len(adv) > 1 else ""
            tc = '<ofd:TextCode X="0" Y="%s"%s>%s</ofd:TextCode>' % (
                _num(size * 1.1), ' DeltaX="%s"' % dx if dx else "", xml_escape(ln))
            color = item.get("color")
            fill = '<ofd:FillColor Value="%s"/>' % xml_attr(color) if color else ""
            objs.append("<ofd:TextObject %s>%s%s</ofd:TextObject>" % (" ".join(attrs), fill, tc))
            lines_meta.append(ln)
        base = "Pages/Page_%d/Content.xml" % pi
        page_entries.append('<ofd:Page ID="%d" BaseLoc="%s"/>' % (page_id, base))
        page_xml.append(("Doc_0/" + base,
                         "".join([_DECL, '<ofd:Page xmlns:ofd="%s">' % NS_OFD,
                                  "<ofd:Area><ofd:PhysicalBox>0 0 %s %s</ofd:PhysicalBox></ofd:Area>" % (_num(pw), _num(ph)),
                                  '<ofd:Content><ofd:Layer ID="%d" Type="Body">' % layer_id, "".join(objs),
                                  "</ofd:Layer></ofd:Content></ofd:Page>"])))
        meta_pages.append(lines_meta)
    max_id = next_id - 1

    # ---- PublicRes.xml
    pub = [_DECL, '<ofd:Res xmlns:ofd="%s"><ofd:Fonts>' % NS_OFD]
    for f in fonts:
        pub.append('<ofd:Font ID="%d" FontName="%s" FamilyName="%s"/>' % (font_ids[f], xml_attr(f), xml_attr(f)))
    pub.append("</ofd:Fonts></ofd:Res>")

    # ---- Document.xml
    doc = "".join([_DECL, '<ofd:Document xmlns:ofd="%s">' % NS_OFD,
                   "<ofd:CommonData><ofd:MaxUnitID>%d</ofd:MaxUnitID>" % max_id,
                   "<ofd:PageArea><ofd:PhysicalBox>0 0 %s %s</ofd:PhysicalBox></ofd:PageArea>" % (_num(pw), _num(ph)),
                   "<ofd:PublicRes>PublicRes.xml</ofd:PublicRes></ofd:CommonData>",
                   "<ofd:Pages>", "".join(page_entries), "</ofd:Pages></ofd:Document>"])

    # ---- OFD.xml
    if doc_id is None:
        doc_id = hashlib.sha256(("%s|%s|%s" % (title, author, created.isoformat())).encode("utf-8")).hexdigest()[:32]
    e = xml_escape
    info = ["<ofd:DocInfo>", "<ofd:DocID>%s</ofd:DocID>" % e(doc_id)]
    if title:
        info.append("<ofd:Title>%s</ofd:Title>" % e(title))
        addt(title)
    if author:
        info.append("<ofd:Author>%s</ofd:Author>" % e(author))
        addt(author)
    if subject:
        info.append("<ofd:Subject>%s</ofd:Subject>" % e(subject))
        addt(subject)
    if abstract:
        info.append("<ofd:Abstract>%s</ofd:Abstract>" % e(abstract))
        addt(abstract)
    info.append("<ofd:CreationDate>%s</ofd:CreationDate>" % created.strftime("%Y-%m-%d"))
    if modified:
        info.append("<ofd:ModDate>%s</ofd:ModDate>" % modified.strftime("%Y-%m-%d"))
    if doc_usage:
        info.append("<ofd:DocUsage>%s</ofd:DocUsage>" % e(doc_usage))
        addt(doc_usage)
    if keywords:
        info.append("<ofd:Keywords>%s</ofd:Keywords>" % "".join("<ofd:Keyword>%s</ofd:Keyword>" % e(k) for k in keywords))
        for k in keywords:
            addt(k)
    if creator:
        info.append("<ofd:Creator>%s</ofd:Creator>" % e(creator))
        addt(creator)
    if creator_version:
        info.append("<ofd:CreatorVersion>%s</ofd:CreatorVersion>" % e(creator_version))
    cd = {"TestMarker": TEST_MARKER_LINE} if marker else {}
    if custom_data:
        cd.update(custom_data)
    if cd:
        info.append("<ofd:CustomDatas>%s</ofd:CustomDatas>" % "".join(
            '<ofd:CustomData Name="%s">%s</ofd:CustomData>' % (xml_attr(k), e(v)) for k, v in cd.items()))
        for k, v in cd.items():
            addt(k)
            addt(v)
    info.append("</ofd:DocInfo>")
    ofd = "".join([_DECL, '<ofd:OFD xmlns:ofd="%s" DocType="OFD" Version="1.0"><ofd:DocBody>' % NS_OFD,
                   "".join(info), "<ofd:DocRoot>Doc_0/Document.xml</ofd:DocRoot></ofd:DocBody></ofd:OFD>"])

    zb = ZipBuilder(created)
    zb.add("OFD.xml", ofd)
    zb.add("Doc_0/Document.xml", doc)
    zb.add("Doc_0/PublicRes.xml", "".join(pub))
    for name, x in page_xml:
        zb.add(name, x)
    art = Artifact(data=zb.bytes(), texts=texts, ext="ofd",
                   meta={"pages": meta_pages, "paragraphs": src_paras, "max_unit_id": max_id, "doc_id": doc_id, "fonts": fonts,
                         "page_count": npages})
    save(art, path)
    return art
