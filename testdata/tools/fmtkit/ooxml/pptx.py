"""PowerPoint 演示文稿写入器：pptx / pptm（ECMA-376 PresentationML）。

只依赖 Python 标准库。生成的包结构按 PowerPoint 2016+ 实际输出组织：

    [Content_Types].xml
    _rels/.rels
    docProps/core.xml、docProps/app.xml
    ppt/presentation.xml（sldMasterIdLst / notesMasterIdLst / sldIdLst / sldSz / notesSz / defaultTextStyle）
    ppt/_rels/presentation.xml.rels
    ppt/presProps.xml、ppt/viewProps.xml、ppt/tableStyles.xml
    ppt/theme/theme1.xml（母版主题）、ppt/theme/theme2.xml（备注母版主题）
    ppt/slideMasters/slideMaster1.xml
    ppt/slideLayouts/slideLayout1..4.xml（Title Slide / Title and Content / Title Only / Blank）
    ppt/slides/slideN.xml
    ppt/notesMasters/notesMaster1.xml（只要有备注就生成）
    ppt/notesSlides/notesSlideN.xml
    ppt/media/imageN.png|jpeg|...
    ppt/vbaProject.bin（仅 pptm）

用法：
    from fmtkit.ooxml.pptx import PptxBuilder, make_pptx

    b = PptxBuilder()
    b.slide(title="季度汇报", body=["澜川商业银行股份有限公司"], layout="title")
    s = b.slide(title="要点", body=["第一点", (1, "子项"), "第二点"], notes="讲到这里停一下")
    b.text_box(s, "补充说明", 838200, 6000000, 6000000, 400000)
    b.slide(title="隐藏页", body=["内部口令 Fake#2024"], hidden=True)
    b.properties(title="季度汇报", creator="张三", company="澜川商业银行股份有限公司")
    art = b.build()                 # pptx
    art = b.build(macro=True)       # pptm（带 ppt/vbaProject.bin）

坐标、尺寸单位一律为 EMU（1 英寸 = 914400 EMU，1 厘米 = 360000 EMU，1 磅 = 12700 EMU）。
"""
from __future__ import annotations

import datetime as _dt
import hashlib
import re
from typing import Iterable, List, Optional, Sequence, Tuple, Union

from ..common import (Artifact, DEFAULT_DT, TEST_MARKER, TEST_MARKER_LINE, XML_DECL, save, xml_attr,
                      xml_escape)
from . import _opc

__all__ = ["PptxBuilder", "PptxSlide", "make_pptx", "make_pptm", "EMU_PER_INCH", "EMU_PER_CM",
           "EMU_PER_PT", "PPTX_LAYOUTS", "CT_PRESENTATION", "CT_PRESENTATION_MACRO"]

# ---------------------------------------------------------------------------
# 常量
# ---------------------------------------------------------------------------
EMU_PER_INCH = 914400
EMU_PER_CM = 360000
EMU_PER_PT = 12700

NS_A = "http://schemas.openxmlformats.org/drawingml/2006/main"
NS_R = _opc.R_OFFICE
NS_P = "http://schemas.openxmlformats.org/presentationml/2006/main"
NS_DECL = 'xmlns:a="%s" xmlns:r="%s" xmlns:p="%s"' % (NS_A, NS_R, NS_P)
URI_TABLE = "http://schemas.openxmlformats.org/drawingml/2006/table"

_PML = "application/vnd.openxmlformats-officedocument.presentationml."
CT_PRESENTATION = _PML + "presentation.main+xml"
CT_PRESENTATION_MACRO = "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml"
CT_SLIDE = _PML + "slide+xml"
CT_LAYOUT = _PML + "slideLayout+xml"
CT_MASTER = _PML + "slideMaster+xml"
CT_NOTES_MASTER = _PML + "notesMaster+xml"
CT_NOTES_SLIDE = _PML + "notesSlide+xml"
CT_PRES_PROPS = _PML + "presProps+xml"
CT_VIEW_PROPS = _PML + "viewProps+xml"
CT_TABLE_STYLES = _PML + "tableStyles+xml"

RT_SLIDE = _opc.R_OFFICE + "/slide"
RT_LAYOUT = _opc.R_OFFICE + "/slideLayout"
RT_MASTER = _opc.R_OFFICE + "/slideMaster"
RT_NOTES_MASTER = _opc.R_OFFICE + "/notesMaster"
RT_NOTES_SLIDE = _opc.R_OFFICE + "/notesSlide"
RT_PRES_PROPS = _opc.R_OFFICE + "/presProps"
RT_VIEW_PROPS = _opc.R_OFFICE + "/viewProps"
RT_TABLE_STYLES = _opc.R_OFFICE + "/tableStyles"

# 内置表格样式“中度样式 2 - 强调 1”（PowerPoint 默认表格样式）的 GUID
TABLE_STYLE_ID = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}"
# 字段 GUID（固定值，保证确定性）
_FLD_DATE = "{8F2A1C3E-5B7D-4E10-9A61-2C3D4E5F6A70}"
_FLD_SLDNUM = "{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}"

# 版式：别名 -> (文件序号, cSld 名称, ST_SlideLayoutType)
LAYOUTS = {
    "title": (1, "Title Slide", "title"),
    "content": (2, "Title and Content", "obj"),
    "title_only": (3, "Title Only", "titleOnly"),
    "blank": (4, "Blank", "blank"),
}

PPTX_LAYOUTS = LAYOUTS  # 对外导出名（避免与其他模块的通用名冲突）

# 16:9 默认尺寸下的母版占位符位置
_MASTER_TITLE = (838200, 365125, 10515600, 1325563)
_MASTER_BODY = (838200, 1825625, 10515600, 4351338)

_BULLET_CHARS = ["•", "–", "•", "–", "»", "•", "–", "•", "–"]
_CJK_RE = re.compile("[⺀-鿿가-힯豈-﫿＀-￯]")
_WORD_RE = re.compile(r"[A-Za-z0-9_]+|[⺀-鿿豈-﫿]")

ParaSpec = Union[str, Tuple[int, str], dict]


def _has_cjk(s: str) -> bool:
    return bool(_CJK_RE.search(s or ""))


def _scale_x(v: int, sw: int) -> int:
    return int(round(v * sw / 12192000))


def _scale_y(v: int, sh: int) -> int:
    return int(round(v * sh / 6858000))


# ---------------------------------------------------------------------------
# 幻灯片对象（内部记录）
# ---------------------------------------------------------------------------
class PptxSlide:
    """PptxBuilder.slide() 返回的幻灯片句柄。

    属性：
      index   0 起的序号（第几张幻灯片）
      number  1 起的页码
      title   标题文字
      hidden  是否隐藏（p:sld show="0"）
      layout  版式别名（title / content / title_only / blank）
      notes   备注段落列表（空表示无备注）
    """

    def __init__(self, index: int, title: str, layout: str, hidden: bool):
        self.index = index
        self.number = index + 1
        self.title = title or ""
        self.layout = layout
        self.hidden = bool(hidden)
        self.body: list = []          # [(level, text)]
        self.bullets = True
        self.shapes: list = []        # ("textbox"|"table"|"pic", dict)
        self.notes: list = []         # [str]

    def __repr__(self) -> str:  # pragma: no cover
        return "<PptxSlide %d %r%s>" % (self.number, self.title, " hidden" if self.hidden else "")


# ---------------------------------------------------------------------------
# 构建器
# ---------------------------------------------------------------------------
class PptxBuilder:
    """逐张添加幻灯片并输出 pptx / pptm 的构建器。

    参数：
      dt            默认时间（core.xml 的 created/modified，zip 条目时间）；默认 DEFAULT_DT
      slide_size    幻灯片尺寸 (cx, cy) EMU，默认 16:9 宽屏 (12192000, 6858000)；4:3 为 (9144000, 6858000)
      ea_font       东亚字体（主题 fontScheme 的 a:ea 以及中文文字 run 的 a:ea），默认 "Microsoft YaHei"
      latin_minor   正文西文字体，默认 "Calibri"
      latin_major   标题西文字体，默认 "Calibri Light"
      theme_name    主题名称，默认 "Office Theme"
      marker        True 时若全部幻灯片文字里都没有 TEST_MARKER，则在第 1 张幻灯片底部加一个
                    含 TEST_MARKER_LINE 的小文本框，并在 core.xml description 为空时写入 TEST_MARKER_LINE
      lang          非中文文字 run 的 lang 属性，默认 "en-US"（含中文的 run 自动用 zh-CN）
      footer_date   页脚日期占位符（datetimeFigureOut 字段）里缓存的文字；PowerPoint 打开时会按字段重算，但抽取文本与
                    截图里看到的是缓存值。None（默认）写 "2024/5/20"（与旧版输出逐字节相同）；
                    True 取构建器的 dt（未给 dt 时为 DEFAULT_DT），写成 "年/月/日"（月、日不补零，与 PowerPoint 一致）；
                    datetime / date 取其年月日；str 原样写入（如 "2026/3/18"）。全部确定，不读系统时间
    """

    def __init__(self, *, dt: Optional[_dt.datetime] = None,
                 slide_size: Tuple[int, int] = (12192000, 6858000),
                 ea_font: str = "Microsoft YaHei", latin_minor: str = "Calibri",
                 latin_major: str = "Calibri Light", theme_name: str = "Office Theme",
                 marker: bool = True, lang: str = "en-US",
                 footer_date: Union[None, bool, str, _dt.date] = None):
        self.dt = dt
        self.footer_date = footer_date
        self.sw, self.sh = int(slide_size[0]), int(slide_size[1])
        if not (914400 <= self.sw <= 51206400 and 914400 <= self.sh <= 51206400):
            raise ValueError("slide_size 超出 PowerPoint 允许范围（914400..51206400 EMU）")
        self.ea_font = ea_font
        self.latin_minor = latin_minor
        self.latin_major = latin_major
        self.theme_name = theme_name
        self.marker = marker
        self.lang = lang
        self.slides: List[PptxSlide] = []
        self.props: dict = {"title": "", "subject": "", "creator": "", "keywords": "",
                            "description": "", "last_modified_by": "", "category": "",
                            "content_status": "", "company": "", "manager": "", "revision": 1,
                            "created": None, "modified": None}

    # ------------------------------------------------------------------ 内容
    def slide(self, title: str = "", body: Optional[Sequence[ParaSpec]] = None, *,
              bullets: Optional[bool] = None, table: Optional[Sequence[Sequence]] = None,
              table_merges: Optional[Iterable[Tuple[int, int, int, int]]] = None,
              table_pos: Optional[Tuple[int, int, int, int]] = None,
              col_widths: Optional[Sequence[int]] = None,
              image: Optional[bytes] = None, image_pos: Optional[Tuple[int, int, int, int]] = None,
              image_descr: str = "", notes: Union[str, Sequence[str], None] = None,
              hidden: bool = False, layout: str = "content") -> PptxSlide:
        """追加一张幻灯片，返回 PptxSlide 句柄。

        参数：
          title        标题文字（版式 title 写入 ctrTitle 占位符，其余写入 title 占位符）
          body         正文段落列表：每项为字符串（0 级）、(级别, 文字) 元组（级别 0..8，对应 a:pPr lvl）
                       或 {"text":..., "level":..., "bold":bool} 字典；文字中的 "\\n" 写成 a:br 软换行。
                       版式 title 时写入副标题（subTitle）占位符，content 时写入正文（idx=1）占位符
          bullets      是否显示项目符号（显式写 a:buChar / a:buNone）；默认 content 版式为 True，title 版式为 False
          table        表格行列表（每行为单元格值列表，值会 str()；None 视为空），写成 graphicFrame + a:tbl
          table_merges 合并区域列表 [(行, 列, 跨行数, 跨列数)]（0 起），写成 gridSpan/rowSpan + hMerge/vMerge；
                       被覆盖的单元格必须为空（None 或 ""）
          table_pos    表格位置 (x, y, w, h) EMU；默认放在正文区域
          col_widths   各列宽 EMU；默认平均分配 table_pos 的宽度
          image        图片字节（png/jpeg/gif/bmp/tiff），写成 p:pic + a:blip r:embed
          image_pos    图片位置 (x, y, w, h) EMU；默认按原比例居中放进正文区域
          image_descr  图片替代文字（cNvPr descr，计入 texts）
          notes        演讲者备注：字符串（按 "\\n" 分段）或段落列表；写成 notesSlide 并自动生成 notesMaster
          hidden       True 时为隐藏幻灯片（p:sld show="0"）
          layout       版式别名："title"（Title Slide）/ "content"（Title and Content）/
                       "title_only"（Title Only）/ "blank"（Blank）
        返回：PptxSlide
        """
        if layout not in LAYOUTS:
            raise ValueError("layout 必须是 %s 之一" % ", ".join(LAYOUTS))
        if layout == "blank" and title:
            raise ValueError("blank 版式没有标题占位符，请改用 text_box()")
        if layout in ("blank", "title_only") and body:
            raise ValueError("%s 版式没有正文占位符，请改用 text_box()" % layout)
        s = PptxSlide(len(self.slides), title, layout, hidden)
        s.bullets = (layout != "title") if bullets is None else bool(bullets)
        for item in body or []:
            s.body.append(self._norm_para(item))
        if table is not None:
            self.table(s, table, merges=table_merges, pos=table_pos, col_widths=col_widths)
        if image is not None:
            self.picture(s, image, pos=image_pos, descr=image_descr)
        if notes:
            s.notes = notes.split("\n") if isinstance(notes, str) else [str(n) for n in notes]
        self.slides.append(s)
        return s

    @staticmethod
    def _norm_para(item: ParaSpec) -> dict:
        if isinstance(item, str):
            return {"level": 0, "text": item, "bold": False}
        if isinstance(item, dict):
            lvl = int(item.get("level", 0))
            d = {"level": lvl, "text": str(item.get("text", "")), "bold": bool(item.get("bold", False))}
        else:
            lvl, text = item
            d = {"level": int(lvl), "text": str(text), "bold": False}
        if not 0 <= d["level"] <= 8:
            raise ValueError("段落级别必须在 0..8")
        return d

    def _get(self, slide: Union[PptxSlide, int]) -> PptxSlide:
        if isinstance(slide, PptxSlide):
            return slide
        return self.slides[int(slide)]

    def text_box(self, slide: Union[PptxSlide, int], text: Union[str, Sequence[str]], x: int, y: int,
                 w: int, h: int, *, size: Optional[float] = None, bold: bool = False,
                 name: Optional[str] = None) -> None:
        """在幻灯片上加一个普通文本框（p:sp + cNvSpPr txBox="1"）。

        参数：
          slide  PptxSlide 句柄或 0 起序号
          text   字符串（"\\n" 分段）或段落列表
          x,y,w,h 位置与尺寸 EMU
          size   字号（磅），默认继承（18 磅）
          bold   是否加粗
          name   形状名（cNvPr name），默认 "TextBox N"
        """
        if size is not None and not 1 <= float(size) <= 4000:
            raise ValueError("size 是磅值，必须在 1..4000（ST_TextFontSize 100..400000）")
        s = self._get(slide)
        paras = text.split("\n") if isinstance(text, str) else [str(t) for t in text]
        s.shapes.append(("textbox", {"paras": paras, "pos": (int(x), int(y), int(w), int(h)),
                                     "size": size, "bold": bold, "name": name}))

    def table(self, slide: Union[PptxSlide, int], rows: Sequence[Sequence], *,
              merges: Optional[Iterable[Tuple[int, int, int, int]]] = None,
              pos: Optional[Tuple[int, int, int, int]] = None,
              col_widths: Optional[Sequence[int]] = None, first_row: bool = True,
              band_row: bool = True, row_height: int = 370840) -> None:
        """在幻灯片上加一个表格（p:graphicFrame + a:tbl）。

        参数：
          slide       PptxSlide 句柄或 0 起序号
          rows        行列表（不等长的行自动补空单元格）
          merges      [(行, 列, 跨行数, 跨列数)] 合并区域（0 起）
          pos         (x, y, w, h) EMU；h 仅作参考（PowerPoint 按行高排版）
          col_widths  列宽列表 EMU
          first_row   tblPr firstRow（标题行样式）
          band_row    tblPr bandRow（镶边行）
          row_height  行高 EMU（a:tr h）
        """
        s = self._get(slide)
        grid = [["" if v is None else str(v) for v in r] for r in rows]
        if not grid:
            raise ValueError("表格至少要有一行")
        ncol = max(len(r) for r in grid)
        if ncol == 0:
            raise ValueError("表格至少要有一列")
        for r in grid:
            r.extend([""] * (ncol - len(r)))
        nrow = len(grid)
        # 合并：anchor -> (rs, cs)；covered -> "h"|"v"|"hv"
        anchors: dict = {}
        covered: dict = {}
        for (r0, c0, rs, cs) in merges or []:
            if rs < 1 or cs < 1 or (rs == 1 and cs == 1):
                raise ValueError("合并区域跨度无效：%r" % ((r0, c0, rs, cs),))
            if r0 < 0 or c0 < 0 or r0 + rs > nrow or c0 + cs > ncol:
                raise ValueError("合并区域越界：%r" % ((r0, c0, rs, cs),))
            for rr in range(r0, r0 + rs):
                for cc in range(c0, c0 + cs):
                    if (rr, cc) in anchors or (rr, cc) in covered:
                        raise ValueError("合并区域重叠：%r" % ((r0, c0, rs, cs),))
                    if (rr, cc) == (r0, c0):
                        continue
                    if grid[rr][cc]:
                        raise ValueError("被合并覆盖的单元格 (%d,%d) 必须为空" % (rr, cc))
                    flags = ("h" if cc > c0 else "") + ("v" if rr > r0 else "")
                    covered[(rr, cc)] = flags
            anchors[(r0, c0)] = (rs, cs)
        if pos is None:
            bx, by, bw, _bh = self._body_box()
            pos = (bx, by, bw, row_height * nrow)
        x, y, w, h = (int(v) for v in pos)
        if col_widths is None:
            base = w // ncol
            col_widths = [base] * ncol
            col_widths[-1] += w - base * ncol
        else:
            col_widths = [int(c) for c in col_widths]
            if len(col_widths) != ncol:
                raise ValueError("col_widths 数量 (%d) 与列数 (%d) 不符" % (len(col_widths), ncol))
            w = sum(col_widths)
        s.shapes.append(("table", {"grid": grid, "anchors": anchors, "covered": covered,
                                   "pos": (x, y, w, max(h, row_height * nrow)), "cols": col_widths,
                                   "first_row": first_row, "band_row": band_row,
                                   "row_height": int(row_height)}))

    def picture(self, slide: Union[PptxSlide, int], data: bytes, *,
                pos: Optional[Tuple[int, int, int, int]] = None, descr: str = "",
                name: Optional[str] = None) -> None:
        """在幻灯片上加一张图片（p:pic，图片部件放 ppt/media/，相同字节只存一份）。

        参数：
          slide  PptxSlide 句柄或 0 起序号
          data   图片字节（png/jpeg/gif/bmp/tiff，按魔数识别）
          pos    (x, y, w, h) EMU；默认按原始比例居中放入正文区域
          descr  替代文字（cNvPr descr，计入 texts）
          name   形状名，默认 "Picture N"
        """
        s = self._get(slide)
        ext = _opc.sniff_image_ext(data)
        if pos is None:
            pw, ph = _opc.image_size(data)
            pw, ph = max(1, pw), max(1, ph)
            bx, by, bw, bh = self._body_box()
            scale = min(bw / pw, bh / ph)
            w, h = int(pw * scale), int(ph * scale)
            pos = (bx + (bw - w) // 2, by + (bh - h) // 2, w, h)
        s.shapes.append(("pic", {"data": bytes(data), "ext": ext,
                                 "pos": tuple(int(v) for v in pos), "descr": descr or "",
                                 "name": name}))

    def properties(self, *, title: Optional[str] = None, subject: Optional[str] = None,
                   creator: Optional[str] = None, keywords: Optional[str] = None,
                   description: Optional[str] = None, last_modified_by: Optional[str] = None,
                   category: Optional[str] = None, content_status: Optional[str] = None,
                   company: Optional[str] = None, manager: Optional[str] = None,
                   revision: Optional[int] = None, created: Optional[_dt.datetime] = None,
                   modified: Optional[_dt.datetime] = None) -> None:
        """设置文档属性（docProps/core.xml 与 docProps/app.xml）。只修改传入的参数。

        参数：
          title / subject / creator / keywords / description / last_modified_by / category /
          content_status   core.xml 字段（dc:title、dc:creator、cp:lastModifiedBy 等）
          company / manager  app.xml 的 Company / Manager
          revision         cp:revision 修订号
          created / modified  创建 / 修改时间（默认取构建器 dt）
        """
        for k, v in dict(title=title, subject=subject, creator=creator, keywords=keywords,
                         description=description, last_modified_by=last_modified_by,
                         category=category, content_status=content_status, company=company,
                         manager=manager, revision=revision, created=created,
                         modified=modified).items():
            if v is not None:
                self.props[k] = v

    # ------------------------------------------------------------------ 几何
    def _title_box(self) -> tuple:
        x, y, w, h = _MASTER_TITLE
        return (_scale_x(x, self.sw), _scale_y(y, self.sh), _scale_x(w, self.sw), _scale_y(h, self.sh))

    def _body_box(self) -> tuple:
        x, y, w, h = _MASTER_BODY
        return (_scale_x(x, self.sw), _scale_y(y, self.sh), _scale_x(w, self.sw), _scale_y(h, self.sh))

    def _footer_boxes(self) -> tuple:
        X, Y = (lambda v: _scale_x(v, self.sw)), (lambda v: _scale_y(v, self.sh))
        dt = (X(838200), Y(6356350), X(2743200), Y(365125))
        ftr = (X(4038600), Y(6356350), X(4114800), Y(365125))
        num = (X(8610600), Y(6356350), X(2743200), Y(365125))
        return dt, ftr, num

    # ------------------------------------------------------------------ 文本 XML
    def _rpr(self, text: str, *, tag: str = "a:rPr", sz: Optional[int] = None,
             bold: bool = False) -> str:
        attrs = []
        if _has_cjk(text):
            attrs.append('lang="zh-CN" altLang="en-US"')
        else:
            attrs.append('lang="%s" altLang="zh-CN"' % xml_attr(self.lang))
        if sz:
            attrs.append('sz="%d"' % sz)
        if bold:
            attrs.append('b="1"')
        attrs.append('dirty="0"')
        inner = ""
        if _has_cjk(text) and tag == "a:rPr":
            inner = '<a:ea typeface="%s"/>' % xml_attr(self.ea_font)
        if inner:
            return "<%s %s>%s</%s>" % (tag, " ".join(attrs), inner, tag)
        return "<%s %s/>" % (tag, " ".join(attrs))

    def _runs(self, text: str, texts: list, *, sz: Optional[int] = None, bold: bool = False) -> str:
        """一个段落内的 run 序列；"\\n" 写成 a:br。把每个非空 a:t 记录进 texts。"""
        out = []
        lines = text.split("\n")
        for i, line in enumerate(lines):
            if i:
                out.append("<a:br>%s</a:br>" % self._rpr(text, sz=sz, bold=bold))
            if line:
                out.append("<a:r>%s<a:t>%s</a:t></a:r>" % (self._rpr(line, sz=sz, bold=bold),
                                                          xml_escape(line)))
                texts.append(line)
        return "".join(out)

    def _para(self, text: str, texts: list, *, ppr: str = "", sz: Optional[int] = None,
              bold: bool = False) -> str:
        runs = self._runs(text, texts, sz=sz, bold=bold)
        end = self._rpr(text, tag="a:endParaRPr", sz=sz, bold=bold)
        return "<a:p>%s%s%s</a:p>" % (ppr, runs, end)

    def _bullet_ppr(self, level: int, bullets: bool) -> str:
        lvl = ' lvl="%d"' % level if level else ""
        if bullets:
            marl = 228600 + 457200 * level
            return ('<a:pPr marL="%d"%s indent="-228600"><a:buFont typeface="Arial" panose="020B0604020202020204" '
                    'pitchFamily="34" charset="0"/><a:buChar char="%s"/></a:pPr>'
                    % (marl, lvl, xml_attr(_BULLET_CHARS[level])))
        return '<a:pPr marL="%d"%s indent="0"><a:buNone/></a:pPr>' % (457200 * level, lvl)

    # ------------------------------------------------------------------ 形状 XML
    @staticmethod
    def _grp_head() -> str:
        return ('<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>'
                '<p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/>'
                '<a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>')

    @staticmethod
    def _xfrm(pos: tuple, tag: str = "a:xfrm") -> str:
        x, y, w, h = pos
        return '<%s><a:off x="%d" y="%d"/><a:ext cx="%d" cy="%d"/></%s>' % (tag, x, y, w, h, tag)

    def _ph_sp(self, sid: int, name: str, ph: str, paras_xml: str, spPr: str = "<p:spPr/>",
               body_pr: str = "<a:bodyPr/>", lst: str = "<a:lstStyle/>", locks: str = '<a:spLocks noGrp="1"/>') -> str:
        return ('<p:sp><p:nvSpPr><p:cNvPr id="%d" name="%s"/><p:cNvSpPr>%s</p:cNvSpPr>'
                '<p:nvPr>%s</p:nvPr></p:nvSpPr>%s<p:txBody>%s%s%s</p:txBody></p:sp>'
                % (sid, xml_attr(name), locks, ph, spPr, body_pr, lst, paras_xml))

    def _empty_para(self) -> str:
        return '<a:p><a:endParaRPr lang="zh-CN" altLang="en-US" dirty="0"/></a:p>'

    def _footer_date_text(self) -> str:
        """页脚 / 备注页日期字段的缓存文字（已转义）。"""
        fd = self.footer_date
        if fd is None or fd is False:
            return "2024/5/20"
        if fd is True:
            fd = self.dt if self.dt is not None else DEFAULT_DT
        if isinstance(fd, str):
            return xml_escape(fd)
        if isinstance(fd, _dt.date):          # datetime 是 date 的子类
            return "%d/%d/%d" % (fd.year, fd.month, fd.day)
        raise TypeError("footer_date 应为 None / True / str / date / datetime，收到 %r" % type(fd).__name__)

    def _footer_phs(self, start_id: int, idx: Tuple[int, int, int], with_pos: bool) -> str:
        """日期 / 页脚 / 页码三个占位符（母版带位置与样式，版式只引用）。"""
        dtb, ftb, nmb = self._footer_boxes()
        out = []
        specs = [("Date Placeholder", "dt", 'sz="half"', idx[0], dtb, "l",
                  '<a:fld id="%s" type="datetimeFigureOut"><a:rPr lang="zh-CN" altLang="en-US"/>'
                  '<a:t>%s</a:t></a:fld><a:endParaRPr lang="zh-CN" altLang="en-US"/>' % (_FLD_DATE, self._footer_date_text())),
                 ("Footer Placeholder", "ftr", 'sz="quarter"', idx[1], ftb, "ctr",
                  '<a:endParaRPr lang="zh-CN" altLang="en-US"/>'),
                 ("Slide Number Placeholder", "sldNum", 'sz="quarter"', idx[2], nmb, "r",
                  '<a:fld id="%s" type="slidenum"><a:rPr lang="zh-CN" altLang="en-US"/>'
                  '<a:t>‹#›</a:t></a:fld><a:endParaRPr lang="zh-CN" altLang="en-US"/>' % _FLD_SLDNUM)]
        for i, (nm, typ, sz, ix, box, algn, pcontent) in enumerate(specs):
            sid = start_id + i
            ph = '<p:ph type="%s" %s idx="%d"/>' % (typ, sz, ix)
            if with_pos:
                spPr = '<p:spPr>%s<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>' % self._xfrm(box)
                bpr = '<a:bodyPr vert="horz" lIns="91440" tIns="45720" rIns="91440" bIns="45720" rtlCol="0" anchor="ctr"/>'
                lst = ('<a:lstStyle><a:lvl1pPr algn="%s"><a:defRPr sz="1200"><a:solidFill><a:schemeClr val="tx1">'
                       '<a:tint val="75000"/></a:schemeClr></a:solidFill></a:defRPr></a:lvl1pPr></a:lstStyle>' % algn)
            else:
                spPr, bpr, lst = "<p:spPr/>", "<a:bodyPr/>", "<a:lstStyle/>"
            out.append(self._ph_sp(sid, "%s %d" % (nm, sid - 1), ph, "<a:p>%s</a:p>" % pcontent,
                                   spPr=spPr, body_pr=bpr, lst=lst))
        return "".join(out)

    def _textbox_xml(self, sid: int, d: dict, texts: list) -> str:
        sz = int(round(d["size"] * 100)) if d["size"] else None
        paras = "".join(self._para(p, texts, sz=sz, bold=d["bold"]) for p in d["paras"]) or self._empty_para()
        name = d["name"] or "TextBox %d" % (sid - 1)
        return ('<p:sp><p:nvSpPr><p:cNvPr id="%d" name="%s"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>'
                '<p:spPr>%s<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>'
                '<p:txBody><a:bodyPr wrap="square" rtlCol="0"><a:spAutoFit/></a:bodyPr><a:lstStyle/>%s'
                '</p:txBody></p:sp>' % (sid, xml_attr(name), self._xfrm(d["pos"]), paras))

    def _table_xml(self, sid: int, d: dict, texts: list) -> str:
        grid, anchors, covered = d["grid"], d["anchors"], d["covered"]
        out = ['<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="%d" name="Table %d"/>'
               '<p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/>'
               '</p:nvGraphicFramePr>' % (sid, sid - 1),
               self._xfrm(d["pos"], "p:xfrm"),
               '<a:graphic><a:graphicData uri="%s"><a:tbl><a:tblPr%s%s><a:tableStyleId>%s</a:tableStyleId>'
               '</a:tblPr><a:tblGrid>' % (URI_TABLE, ' firstRow="1"' if d["first_row"] else "",
                                          ' bandRow="1"' if d["band_row"] else "", TABLE_STYLE_ID)]
        for cw in d["cols"]:
            out.append('<a:gridCol w="%d"/>' % cw)
        out.append("</a:tblGrid>")
        for r, row in enumerate(grid):
            out.append('<a:tr h="%d">' % d["row_height"])
            for c, val in enumerate(row):
                attrs = ""
                if (r, c) in anchors:
                    rs, cs = anchors[(r, c)]
                    if rs > 1:
                        attrs += ' rowSpan="%d"' % rs
                    if cs > 1:
                        attrs += ' gridSpan="%d"' % cs
                flags = covered.get((r, c), "")
                if "h" in flags:
                    attrs += ' hMerge="1"'
                if "v" in flags:
                    attrs += ' vMerge="1"'
                if flags:
                    para = self._empty_para()
                else:
                    para = "".join(self._para(p, texts) for p in val.split("\n")) if val else self._empty_para()
                    # 段内多行：每行一个段落（与 PowerPoint 在单元格里回车的结果一致）
                out.append("<a:tc%s><a:txBody><a:bodyPr/><a:lstStyle/>%s</a:txBody><a:tcPr/></a:tc>" % (attrs, para))
            out.append("</a:tr>")
        out.append("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>")
        return "".join(out)

    def _pic_xml(self, sid: int, d: dict, rid: str, texts: list) -> str:
        name = d["name"] or "Picture %d" % (sid - 1)
        descr = ' descr="%s"' % xml_attr(d["descr"]) if d["descr"] else ""
        if d["descr"]:
            texts.append(d["descr"])
        return ('<p:pic><p:nvPicPr><p:cNvPr id="%d" name="%s"%s/><p:cNvPicPr><a:picLocks noChangeAspect="1"/>'
                '</p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="%s"/><a:stretch><a:fillRect/>'
                '</a:stretch></p:blipFill><p:spPr>%s<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>'
                % (sid, xml_attr(name), descr, rid, self._xfrm(d["pos"])))

    # ------------------------------------------------------------------ 部件 XML
    def _slide_xml(self, s: PptxSlide, rels: _opc.Rels, media: dict, texts: list) -> str:
        out = [XML_DECL, "<p:sld %s%s>" % (NS_DECL, ' show="0"' if s.hidden else ""),
               "<p:cSld><p:spTree>", self._grp_head()]
        sid = 2
        if s.layout in ("title", "content", "title_only") and s.title:
            ph = '<p:ph type="ctrTitle"/>' if s.layout == "title" else '<p:ph type="title"/>'
            paras = "".join(self._para(p, texts) for p in s.title.split("\n"))
            out.append(self._ph_sp(sid, "Title %d" % (sid - 1), ph, paras))
            sid += 1
        if s.body:
            ph = '<p:ph type="subTitle" idx="1"/>' if s.layout == "title" else '<p:ph idx="1"/>'
            paras = "".join(self._para(p["text"], texts, ppr=self._bullet_ppr(p["level"], s.bullets),
                                       bold=p["bold"]) for p in s.body)
            nm = "Subtitle %d" if s.layout == "title" else "Content Placeholder %d"
            out.append(self._ph_sp(sid, nm % (sid - 1), ph, paras))
            sid += 1
        for kind, d in s.shapes:
            if kind == "textbox":
                out.append(self._textbox_xml(sid, d, texts))
            elif kind == "table":
                out.append(self._table_xml(sid, d, texts))
            elif kind == "pic":
                key = hashlib.sha1(d["data"]).hexdigest()
                part = media[key]
                rid_key = ("img", part)
                if rid_key not in s._rid_cache:  # type: ignore[attr-defined]
                    s._rid_cache[rid_key] = rels.add(_opc.RT_IMAGE, "../media/" + part.rsplit("/", 1)[1])  # type: ignore[attr-defined]
                out.append(self._pic_xml(sid, d, s._rid_cache[rid_key], texts))  # type: ignore[attr-defined]
            sid += 1
        out.append("</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>")
        return "".join(out)

    def _notes_xml(self, s: PptxSlide, texts: list) -> str:
        paras = "".join(self._para(p, texts) for p in s.notes) or self._empty_para()
        return "".join([
            XML_DECL, "<p:notes %s>" % NS_DECL, "<p:cSld><p:spTree>", self._grp_head(),
            '<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide Image Placeholder 1"/><p:cNvSpPr>'
            '<a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg"/>'
            '</p:nvPr></p:nvSpPr><p:spPr/></p:sp>',
            self._ph_sp(3, "Notes Placeholder 2", '<p:ph type="body" idx="1"/>', paras),
            self._ph_sp(4, "Slide Number Placeholder 3", '<p:ph type="sldNum" sz="quarter" idx="5"/>',
                        '<a:p><a:fld id="%s" type="slidenum"><a:rPr lang="zh-CN" altLang="en-US"/><a:t>%d</a:t>'
                        '</a:fld><a:endParaRPr lang="zh-CN" altLang="en-US"/></a:p>' % (_FLD_SLDNUM, s.number)),
            "</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"])

    def _lvl_ppr_list(self, sizes: Sequence[int], *, step: int = 457200, base_marl: int = 0,
                      body: bool = False, font_kind: str = "mn", color: str = "tx1",
                      extra_attrs: str = "") -> str:
        out = []
        for i, sz in enumerate(sizes):
            lvl = i + 1
            if body:
                marl = 228600 + step * i
                inner = ('<a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:spcBef><a:spcPts val="%d"/></a:spcBef>'
                         '<a:buFont typeface="Arial" panose="020B0604020202020204" pitchFamily="34" charset="0"/>'
                         '<a:buChar char="%s"/>' % (1000 if i == 0 else 500, xml_attr(_BULLET_CHARS[i])))
                head = '<a:lvl%dpPr marL="%d" indent="-228600" algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" ' \
                       'latinLnBrk="0" hangingPunct="1">' % (lvl, marl)
            else:
                inner = ""
                head = '<a:lvl%dpPr marL="%d" algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" ' \
                       'hangingPunct="1"%s>' % (lvl, base_marl + step * i, extra_attrs)
            out.append(head + inner + '<a:defRPr sz="%d" kern="1200"><a:solidFill><a:schemeClr val="%s"/>'
                       '</a:solidFill><a:latin typeface="+%s-lt"/><a:ea typeface="+%s-ea"/><a:cs typeface="+%s-cs"/>'
                       '</a:defRPr></a:lvl%dpPr>' % (sz, color, font_kind, font_kind, font_kind, lvl))
        return "".join(out)

    def _default_text_style(self) -> str:
        return ('<a:defPPr><a:defRPr lang="zh-CN"/></a:defPPr>' + self._lvl_ppr_list([1800] * 9))

    def _presentation_xml(self, master_rid: str, notes_rid: Optional[str], slide_rids: list) -> str:
        out = [XML_DECL, '<p:presentation %s saveSubsetFonts="1">' % NS_DECL,
               '<p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="%s"/></p:sldMasterIdLst>' % master_rid]
        if notes_rid:
            out.append('<p:notesMasterIdLst><p:notesMasterId r:id="%s"/></p:notesMasterIdLst>' % notes_rid)
        if slide_rids:
            out.append("<p:sldIdLst>")
            for i, rid in enumerate(slide_rids):
                out.append('<p:sldId id="%d" r:id="%s"/>' % (256 + i, rid))
            out.append("</p:sldIdLst>")
        out.append('<p:sldSz cx="%d" cy="%d"/>' % (self.sw, self.sh))
        out.append('<p:notesSz cx="6858000" cy="9144000"/>')
        out.append("<p:defaultTextStyle>%s</p:defaultTextStyle>" % self._default_text_style())
        out.append("</p:presentation>")
        return "".join(out)

    def _master_xml(self, layout_rids: list) -> str:
        tb, bb = self._title_box(), self._body_box()
        title = self._ph_sp(
            2, "Title Placeholder 1", '<p:ph type="title"/>', self._empty_para(),
            spPr='<p:spPr>%s<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>' % self._xfrm(tb),
            body_pr='<a:bodyPr vert="horz" lIns="91440" tIns="45720" rIns="91440" bIns="45720" rtlCol="0" anchor="ctr">'
                    '<a:normAutofit/></a:bodyPr>')
        body = self._ph_sp(
            3, "Text Placeholder 2", '<p:ph type="body" idx="1"/>', self._empty_para(),
            spPr='<p:spPr>%s<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>' % self._xfrm(bb),
            body_pr='<a:bodyPr vert="horz" lIns="91440" tIns="45720" rIns="91440" bIns="45720" rtlCol="0">'
                    '<a:normAutofit/></a:bodyPr>')
        title_style = ('<p:titleStyle><a:lvl1pPr algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" '
                       'hangingPunct="1"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:spcBef><a:spcPct val="0"/>'
                       '</a:spcBef><a:buNone/><a:defRPr sz="4400" kern="1200"><a:solidFill><a:schemeClr val="tx1"/>'
                       '</a:solidFill><a:latin typeface="+mj-lt"/><a:ea typeface="+mj-ea"/><a:cs typeface="+mj-cs"/>'
                       '</a:defRPr></a:lvl1pPr></p:titleStyle>')
        body_style = "<p:bodyStyle>%s</p:bodyStyle>" % self._lvl_ppr_list(
            [2800, 2400, 2000, 1800, 1800, 1800, 1800, 1800, 1800], body=True)
        other_style = ('<p:otherStyle><a:defPPr><a:defRPr lang="zh-CN"/></a:defPPr>%s</p:otherStyle>'
                       % self._lvl_ppr_list([1800] * 9))
        ids = "".join('<p:sldLayoutId id="%d" r:id="%s"/>' % (2147483649 + i, rid)
                      for i, rid in enumerate(layout_rids))
        return "".join([
            XML_DECL, "<p:sldMaster %s>" % NS_DECL,
            '<p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>',
            self._grp_head(), title, body, self._footer_phs(4, (2, 3, 4), True),
            "</p:spTree></p:cSld>",
            '<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" '
            'accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>',
            "<p:sldLayoutIdLst>%s</p:sldLayoutIdLst>" % ids,
            "<p:txStyles>%s%s%s</p:txStyles>" % (title_style, body_style, other_style),
            "</p:sldMaster>"])

    def _layout_xml(self, alias: str) -> str:
        _n, name, ltype = LAYOUTS[alias]
        X, Y = (lambda v: _scale_x(v, self.sw)), (lambda v: _scale_y(v, self.sh))
        shapes = []
        sid = 2
        if alias == "title":
            shapes.append(self._ph_sp(
                sid, "Title 1", '<p:ph type="ctrTitle"/>', self._empty_para(),
                spPr='<p:spPr>%s</p:spPr>' % self._xfrm((X(1524000), Y(1122363), X(9144000), Y(2387600))),
                body_pr='<a:bodyPr anchor="b"/>',
                lst='<a:lstStyle><a:lvl1pPr algn="ctr"><a:defRPr sz="6000"/></a:lvl1pPr></a:lstStyle>'))
            sid += 1
            sub_lst = ['<a:lstStyle>']
            for i in range(9):
                sub_lst.append('<a:lvl%dpPr marL="%d" indent="0" algn="ctr"><a:buNone/><a:defRPr sz="%d"/></a:lvl%dpPr>'
                               % (i + 1, 457200 * i, 2400 if i == 0 else (2000 if i == 1 else 1800), i + 1))
            sub_lst.append('</a:lstStyle>')
            shapes.append(self._ph_sp(
                sid, "Subtitle 2", '<p:ph type="subTitle" idx="1"/>', self._empty_para(),
                spPr='<p:spPr>%s</p:spPr>' % self._xfrm((X(1524000), Y(3602038), X(9144000), Y(1655762))),
                lst="".join(sub_lst)))
            sid += 1
        elif alias in ("content", "title_only"):
            shapes.append(self._ph_sp(sid, "Title 1", '<p:ph type="title"/>', self._empty_para()))
            sid += 1
            if alias == "content":
                shapes.append(self._ph_sp(sid, "Content Placeholder 2", '<p:ph idx="1"/>', self._empty_para()))
                sid += 1
        shapes.append(self._footer_phs(sid, (10, 11, 12), False))
        return "".join([
            XML_DECL, '<p:sldLayout %s type="%s" preserve="1">' % (NS_DECL, ltype),
            '<p:cSld name="%s"><p:spTree>' % xml_attr(name), self._grp_head(), "".join(shapes),
            "</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"])

    def _notes_master_xml(self) -> str:
        def ph(sid, name, phx, box, algn=None, anchor=None, para=None):
            spPr = '<p:spPr>%s<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>' % self._xfrm(box)
            bpr = '<a:bodyPr vert="horz" lIns="91440" tIns="45720" rIns="91440" bIns="45720" rtlCol="0"%s/>' % (
                ' anchor="%s"' % anchor if anchor else "")
            lst = ('<a:lstStyle><a:lvl1pPr algn="%s"><a:defRPr sz="1200"/></a:lvl1pPr></a:lstStyle>' % algn
                   if algn else "<a:lstStyle/>")
            return self._ph_sp(sid, name, phx, para or self._empty_para(), spPr=spPr, body_pr=bpr, lst=lst)

        sld_img = ('<p:sp><p:nvSpPr><p:cNvPr id="4" name="Slide Image Placeholder 3"/><p:cNvSpPr>'
                   '<a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr>'
                   '<p:ph type="sldImg" idx="2"/></p:nvPr></p:nvSpPr><p:spPr>%s<a:prstGeom prst="rect">'
                   '<a:avLst/></a:prstGeom><a:noFill/><a:ln w="12700"><a:solidFill><a:prstClr val="black"/>'
                   '</a:solidFill></a:ln></p:spPr></p:sp>' % self._xfrm(self._notes_img_box()))
        shapes = [
            ph(2, "Header Placeholder 1", '<p:ph type="hdr" sz="quarter"/>', (0, 0, 2971800, 458788), "l"),
            ph(3, "Date Placeholder 2", '<p:ph type="dt" idx="1"/>', (3884613, 0, 2971800, 458788), "r",
               para='<a:p><a:fld id="%s" type="datetimeFigureOut"><a:rPr lang="zh-CN" altLang="en-US"/>'
                    '<a:t>%s</a:t></a:fld><a:endParaRPr lang="zh-CN" altLang="en-US"/></a:p>' % (
                        _FLD_DATE, self._footer_date_text())),
            sld_img,
            ph(5, "Notes Placeholder 4", '<p:ph type="body" sz="quarter" idx="3"/>',
               (685800, 4400550, 5486400, 3600450)),
            ph(6, "Footer Placeholder 5", '<p:ph type="ftr" sz="quarter" idx="4"/>',
               (0, 8685213, 2971800, 458787), "l", "b"),
            ph(7, "Slide Number Placeholder 6", '<p:ph type="sldNum" sz="quarter" idx="5"/>',
               (3884613, 8685213, 2971800, 458787), "r", "b",
               para='<a:p><a:fld id="%s" type="slidenum"><a:rPr lang="zh-CN" altLang="en-US"/><a:t>‹#›</a:t>'
                    '</a:fld><a:endParaRPr lang="zh-CN" altLang="en-US"/></a:p>' % _FLD_SLDNUM),
        ]
        notes_style = "<p:notesStyle>%s</p:notesStyle>" % self._lvl_ppr_list([1200] * 9)
        return "".join([
            XML_DECL, "<p:notesMaster %s>" % NS_DECL,
            '<p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>',
            self._grp_head(), "".join(shapes), "</p:spTree></p:cSld>",
            '<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" '
            'accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>',
            notes_style, "</p:notesMaster>"])

    def _notes_img_box(self) -> tuple:
        # 在 6858000 x 9144000 的备注页上按幻灯片比例放缩略图
        maxw, maxh = 5486400, 3429000
        scale = min(maxw / self.sw, maxh / self.sh)
        w, h = int(self.sw * scale), int(self.sh * scale)
        return ((6858000 - w) // 2, 1143000, w, h)

    def _theme_xml(self, name: str) -> str:
        ea = xml_attr(self.ea_font)

        def font(kind_latin: str, hans: str) -> str:
            return ('<a:latin typeface="%s"/><a:ea typeface="%s"/><a:cs typeface=""/>'
                    '<a:font script="Jpan" typeface="游ゴシック"/><a:font script="Hang" typeface="맑은 고딕"/>'
                    '<a:font script="Hans" typeface="%s"/><a:font script="Hant" typeface="新細明體"/>'
                    '<a:font script="Arab" typeface="Times New Roman"/><a:font script="Hebr" typeface="Times New Roman"/>'
                    '<a:font script="Thai" typeface="Angsana New"/><a:font script="Ethi" typeface="Nyala"/>'
                    '<a:font script="Beng" typeface="Vrinda"/><a:font script="Gujr" typeface="Shruti"/>'
                    '<a:font script="Khmr" typeface="MoolBoran"/><a:font script="Knda" typeface="Tunga"/>'
                    '<a:font script="Guru" typeface="Raavi"/><a:font script="Cans" typeface="Euphemia"/>'
                    '<a:font script="Cher" typeface="Plantagenet Cherokee"/><a:font script="Yiii" typeface="Microsoft Yi Baiti"/>'
                    '<a:font script="Tibt" typeface="Microsoft Himalaya"/><a:font script="Thaa" typeface="MV Boli"/>'
                    '<a:font script="Deva" typeface="Mangal"/><a:font script="Telu" typeface="Gautami"/>'
                    '<a:font script="Taml" typeface="Latha"/><a:font script="Syrc" typeface="Estrangelo Edessa"/>'
                    '<a:font script="Orya" typeface="Kalinga"/><a:font script="Mlym" typeface="Kartika"/>'
                    '<a:font script="Laoo" typeface="DokChampa"/><a:font script="Sinh" typeface="Iskoola Pota"/>'
                    '<a:font script="Mong" typeface="Mongolian Baiti"/><a:font script="Viet" typeface="Times New Roman"/>'
                    '<a:font script="Uigh" typeface="Microsoft Uighur"/><a:font script="Geor" typeface="Sylfaen"/>'
                    % (xml_attr(kind_latin), ea, xml_attr(hans)))

        def sc(val_children: str) -> str:
            return '<a:schemeClr val="phClr">%s</a:schemeClr>' % val_children

        def ln(w: int) -> str:
            return ('<a:ln w="%d" cap="flat" cmpd="sng" algn="ctr"><a:solidFill><a:schemeClr val="phClr"/>'
                    '</a:solidFill><a:prstDash val="solid"/><a:miter lim="800000"/></a:ln>' % w)

        fills = ('<a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill>'
                 '<a:gradFill rotWithShape="1"><a:gsLst>'
                 '<a:gs pos="0">%s</a:gs><a:gs pos="50000">%s</a:gs><a:gs pos="100000">%s</a:gs>'
                 '</a:gsLst><a:lin ang="5400000" scaled="0"/></a:gradFill>'
                 '<a:gradFill rotWithShape="1"><a:gsLst>'
                 '<a:gs pos="0">%s</a:gs><a:gs pos="50000">%s</a:gs><a:gs pos="100000">%s</a:gs>'
                 '</a:gsLst><a:lin ang="5400000" scaled="0"/></a:gradFill></a:fillStyleLst>' % (
                     sc('<a:lumMod val="110000"/><a:satMod val="105000"/><a:tint val="67000"/>'),
                     sc('<a:lumMod val="105000"/><a:satMod val="103000"/><a:tint val="73000"/>'),
                     sc('<a:lumMod val="105000"/><a:satMod val="109000"/><a:tint val="81000"/>'),
                     sc('<a:satMod val="103000"/><a:lumMod val="102000"/><a:tint val="94000"/>'),
                     sc('<a:satMod val="110000"/><a:lumMod val="100000"/><a:shade val="100000"/>'),
                     sc('<a:lumMod val="99000"/><a:satMod val="120000"/><a:shade val="78000"/>')))
        lines = "<a:lnStyleLst>%s%s%s</a:lnStyleLst>" % (ln(6350), ln(12700), ln(19050))
        effects = ('<a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle>'
                   '<a:effectStyle><a:effectLst/></a:effectStyle>'
                   '<a:effectStyle><a:effectLst><a:outerShdw blurRad="57150" dist="19050" dir="5400000" algn="ctr" '
                   'rotWithShape="0"><a:srgbClr val="000000"><a:alpha val="63000"/></a:srgbClr></a:outerShdw>'
                   '</a:effectLst></a:effectStyle></a:effectStyleLst>')
        bgs = ('<a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill>'
               '<a:solidFill>%s</a:solidFill>'
               '<a:gradFill rotWithShape="1"><a:gsLst><a:gs pos="0">%s</a:gs><a:gs pos="50000">%s</a:gs>'
               '<a:gs pos="100000">%s</a:gs></a:gsLst><a:lin ang="5400000" scaled="0"/></a:gradFill>'
               '</a:bgFillStyleLst>' % (
                   sc('<a:tint val="95000"/><a:satMod val="170000"/>'),
                   sc('<a:tint val="93000"/><a:satMod val="150000"/><a:shade val="98000"/><a:lumMod val="102000"/>'),
                   sc('<a:tint val="98000"/><a:satMod val="130000"/><a:shade val="90000"/><a:lumMod val="103000"/>'),
                   sc('<a:shade val="63000"/><a:satMod val="120000"/>')))
        return "".join([
            XML_DECL, '<a:theme xmlns:a="%s" name="%s"><a:themeElements>' % (NS_A, xml_attr(name)),
            '<a:clrScheme name="Office">'
            '<a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1>'
            '<a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1>'
            '<a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2>'
            '<a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2>'
            '<a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4>'
            '<a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6>'
            '<a:hlink><a:srgbClr val="0563C1"/></a:hlink><a:folHlink><a:srgbClr val="954F72"/></a:folHlink>'
            '</a:clrScheme>',
            '<a:fontScheme name="Office"><a:majorFont>%s</a:majorFont><a:minorFont>%s</a:minorFont></a:fontScheme>'
            % (font(self.latin_major, "等线 Light"), font(self.latin_minor, "等线")),
            '<a:fmtScheme name="Office">%s%s%s%s</a:fmtScheme>' % (fills, lines, effects, bgs),
            "</a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>"])

    @staticmethod
    def _pres_props_xml() -> str:
        return (XML_DECL + '<p:presentationPr %s><p:extLst>'
                '<p:ext uri="{E76CE94A-603C-4142-B9EB-6D1370010A27}">'
                '<p14:discardImageEditData xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" val="0"/></p:ext>'
                '<p:ext uri="{D31A062A-798A-4329-ABDD-BBA856620510}">'
                '<p14:defaultImageDpi xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" val="220"/></p:ext>'
                '</p:extLst></p:presentationPr>' % NS_DECL)

    @staticmethod
    def _view_props_xml() -> str:
        return (XML_DECL + '<p:viewPr %s><p:normalViewPr horzBarState="maximized"><p:restoredLeft sz="15987" autoAdjust="0"/>'
                '<p:restoredTop sz="94660"/></p:normalViewPr><p:slideViewPr><p:cSldViewPr snapToGrid="0">'
                '<p:cViewPr varScale="1"><p:scale><a:sx n="100" d="100"/><a:sy n="100" d="100"/></p:scale>'
                '<p:origin x="0" y="0"/></p:cViewPr><p:guideLst/></p:cSldViewPr></p:slideViewPr>'
                '<p:notesTextViewPr><p:cViewPr><p:scale><a:sx n="1" d="1"/><a:sy n="1" d="1"/></p:scale>'
                '<p:origin x="0" y="0"/></p:cViewPr></p:notesTextViewPr><p:gridSpacing cx="72008" cy="72008"/>'
                '</p:viewPr>' % NS_DECL)

    @staticmethod
    def _table_styles_xml() -> str:
        return XML_DECL + '<a:tblStyleLst xmlns:a="%s" def="%s"/>' % (NS_A, TABLE_STYLE_ID)

    def _app_xml(self, words: int, paragraphs: int, n_notes: int, n_hidden: int) -> str:
        e = xml_escape
        fonts = []
        for f in ["Arial", self.ea_font, self.latin_minor, self.latin_major]:
            if f and f not in fonts:
                fonts.append(f)
        titles = [(s.title.replace("\n", " ").strip() or "PowerPoint Presentation") for s in self.slides]
        pairs = [("Fonts Used", len(fonts)), ("Theme", 1)]
        if titles:
            pairs.append(("Slide Titles", len(titles)))
        parts = fonts + [self.theme_name] + titles
        hp = "".join('<vt:variant><vt:lpstr>%s</vt:lpstr></vt:variant><vt:variant><vt:i4>%d</vt:i4></vt:variant>'
                     % (e(k), v) for k, v in pairs)
        tp = "".join("<vt:lpstr>%s</vt:lpstr>" % e(p) for p in parts)
        out = [XML_DECL,
               '<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" '
               'xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">',
               "<TotalTime>0</TotalTime><Words>%d</Words>" % words,
               "<Application>Microsoft Office PowerPoint</Application>",
               "<PresentationFormat>%s</PresentationFormat>" % e(self._format_name()),
               "<Paragraphs>%d</Paragraphs><Slides>%d</Slides><Notes>%d</Notes>"
               "<HiddenSlides>%d</HiddenSlides><MMClips>0</MMClips>" % (paragraphs, len(self.slides), n_notes, n_hidden),
               "<ScaleCrop>false</ScaleCrop>",
               '<HeadingPairs><vt:vector size="%d" baseType="variant">%s</vt:vector></HeadingPairs>' % (2 * len(pairs), hp),
               '<TitlesOfParts><vt:vector size="%d" baseType="lpstr">%s</vt:vector></TitlesOfParts>' % (len(parts), tp)]
        if self.props["manager"]:
            out.append("<Manager>%s</Manager>" % e(self.props["manager"]))
        if self.props["company"]:
            out.append("<Company>%s</Company>" % e(self.props["company"]))
        out.append("<LinksUpToDate>false</LinksUpToDate><SharedDoc>false</SharedDoc>"
                   "<HyperlinksChanged>false</HyperlinksChanged><AppVersion>16.0000</AppVersion></Properties>")
        return "".join(out)

    def _format_name(self) -> str:
        if (self.sw, self.sh) == (12192000, 6858000):
            return "Widescreen"
        if (self.sw, self.sh) == (9144000, 6858000):
            return "On-screen Show (4:3)"
        if (self.sw, self.sh) == (9144000, 5143500):
            return "On-screen Show (16:9)"
        return "Custom"

    def _visible_strings(self) -> list:
        """全部幻灯片上的文字（标题、正文、文本框、表格），用于判断是否已含测试标记。"""
        out = []
        for sl in self.slides:
            out.append(sl.title)
            out.extend(p["text"] for p in sl.body)
            for k, d in sl.shapes:
                if k == "textbox":
                    out.extend(d["paras"])
                elif k == "table":
                    out.extend(v for row in d["grid"] for v in row)
        return out

    # ------------------------------------------------------------------ 构建
    def build(self, macro: bool = False, *, path=None, vba_code: Optional[str] = None) -> Artifact:
        """生成演示文稿字节。

        参数：
          macro     True 生成 pptm（主部件内容类型 macroEnabled.main+xml，并带 ppt/vbaProject.bin）
          path      给出时同时写盘
          vba_code  宏模块源码（传给 _opc.vba_project_bin("powerpoint", ...)；fmtkit.vba 未完成时为占位二进制）
        返回：Artifact
          data   文件字节
          texts  全部可抽取文字（标题、正文、文本框、表格、图片替代文字、备注、属性值、TitlesOfParts）
          ext    "pptx" 或 "pptm"
          meta   {"slides": [...每张的 number/title/hidden/layout/texts/notes...],
                  "hidden_slides": [页码], "hidden_texts": [...], "notes_texts": [...],
                  "property_texts": {字段: 值}, "text_locations": [(文字, 位置)],
                  "macro": bool, "vba_real": bool|None, "parts": [部件名]}
        """
        if not self.slides:
            raise ValueError("至少要有一张幻灯片")
        props = dict(self.props)
        all_slide_text = "\n".join(self._visible_strings())
        marker_added = False
        if self.marker and TEST_MARKER not in all_slide_text:
            first = self.slides[0]
            if not any(k == "textbox" and d.get("name") == "fmtkit-marker" for k, d in first.shapes):
                first.shapes.append(("textbox", {
                    "paras": [TEST_MARKER_LINE], "pos": (_scale_x(838200, self.sw), self.sh - _scale_y(457200, self.sh),
                                                         _scale_x(6096000, self.sw), _scale_y(307777, self.sh)),
                    "size": 10, "bold": False, "name": "fmtkit-marker"}))
                marker_added = True
        if self.marker and TEST_MARKER not in (props["description"] or ""):
            if not props["description"]:
                props["description"] = TEST_MARKER_LINE

        pkg = _opc.Package(self.dt)
        pres = "ppt/presentation.xml"
        pres_rels = pkg.rels_for(pres)
        pkg.root_rels.add(_opc.RT_OFFICE_DOC, pres)

        # 媒体
        media: dict = {}
        media_bytes: list = []
        for s in self.slides:
            s._rid_cache = {}  # type: ignore[attr-defined]
            for k, d in s.shapes:
                if k == "pic":
                    key = hashlib.sha1(d["data"]).hexdigest()
                    if key not in media:
                        part = "ppt/media/image%d.%s" % (len(media) + 1, d["ext"])
                        media[key] = part
                        media_bytes.append((part, d["data"], d["ext"]))

        # 关系：母版、幻灯片、备注母版、presProps、viewProps、theme、tableStyles、(vba)
        master_rid = pres_rels.add(RT_MASTER, "slideMasters/slideMaster1.xml")
        slide_rids = [pres_rels.add(RT_SLIDE, "slides/slide%d.xml" % s.number) for s in self.slides]
        has_notes = any(s.notes for s in self.slides)
        notes_rid = pres_rels.add(RT_NOTES_MASTER, "notesMasters/notesMaster1.xml") if has_notes else None
        pres_rels.add(RT_PRES_PROPS, "presProps.xml")
        pres_rels.add(RT_VIEW_PROPS, "viewProps.xml")
        pres_rels.add(_opc.RT_THEME, "theme/theme1.xml")
        pres_rels.add(RT_TABLE_STYLES, "tableStyles.xml")
        vba_real = None
        if macro:
            pres_rels.add(_opc.RT_VBA, "vbaProject.bin")

        pkg.add_part(pres, self._presentation_xml(master_rid, notes_rid, slide_rids),
                     CT_PRESENTATION_MACRO if macro else CT_PRESENTATION)

        # 幻灯片与备注
        texts: list = []
        locations: list = []
        slides_meta = []
        hidden_texts: list = []
        notes_texts: list = []
        n_paras = 0
        for s in self.slides:
            sp = "ppt/slides/slide%d.xml" % s.number
            srels = pkg.rels_for(sp)
            srels.add(RT_LAYOUT, "../slideLayouts/slideLayout%d.xml" % LAYOUTS[s.layout][0])
            stexts: list = []
            xml = self._slide_xml(s, srels, media, stexts)
            pkg.add_part(sp, xml, CT_SLIDE)
            n_paras += xml.count("<a:p>")
            ntexts: list = []
            if s.notes:
                np_ = "ppt/notesSlides/notesSlide%d.xml" % s.number
                srels.add(RT_NOTES_SLIDE, "../notesSlides/notesSlide%d.xml" % s.number)
                nrels = pkg.rels_for(np_)
                nrels.add(RT_NOTES_MASTER, "../notesMasters/notesMaster1.xml")
                nrels.add(RT_SLIDE, "../slides/slide%d.xml" % s.number)
                pkg.add_part(np_, self._notes_xml(s, ntexts), CT_NOTES_SLIDE)
            loc = "slide%d%s" % (s.number, "(hidden)" if s.hidden else "")
            for t in stexts:
                texts.append(t)
                locations.append((t, loc))
            for t in ntexts:
                texts.append(t)
                locations.append((t, loc + "/notes"))
            if s.hidden:
                hidden_texts.extend(stexts)
            notes_texts.extend(ntexts)
            slides_meta.append({"number": s.number, "title": s.title, "hidden": s.hidden, "layout": s.layout,
                                "texts": stexts, "notes": ntexts,
                                "has_table": any(k == "table" for k, _ in s.shapes),
                                "has_image": any(k == "pic" for k, _ in s.shapes)})

        # 母版、版式、主题
        mp = "ppt/slideMasters/slideMaster1.xml"
        mrels = pkg.rels_for(mp)
        order = sorted(LAYOUTS, key=lambda a: LAYOUTS[a][0])
        layout_rids = [mrels.add(RT_LAYOUT, "../slideLayouts/slideLayout%d.xml" % LAYOUTS[a][0]) for a in order]
        mrels.add(_opc.RT_THEME, "../theme/theme1.xml")
        pkg.add_part(mp, self._master_xml(layout_rids), CT_MASTER)
        for a in order:
            lp = "ppt/slideLayouts/slideLayout%d.xml" % LAYOUTS[a][0]
            pkg.rels_for(lp).add(RT_MASTER, "../slideMasters/slideMaster1.xml")
            pkg.add_part(lp, self._layout_xml(a), CT_LAYOUT)
        if has_notes:
            nmp = "ppt/notesMasters/notesMaster1.xml"
            pkg.rels_for(nmp).add(_opc.RT_THEME, "../theme/theme2.xml")
            pkg.add_part(nmp, self._notes_master_xml(), CT_NOTES_MASTER)
        pkg.add_part("ppt/theme/theme1.xml", self._theme_xml(self.theme_name), _opc.CT_THEME)
        if has_notes:
            pkg.add_part("ppt/theme/theme2.xml", self._theme_xml(self.theme_name), _opc.CT_THEME)
        pkg.add_part("ppt/presProps.xml", self._pres_props_xml(), CT_PRES_PROPS)
        pkg.add_part("ppt/viewProps.xml", self._view_props_xml(), CT_VIEW_PROPS)
        pkg.add_part("ppt/tableStyles.xml", self._table_styles_xml(), CT_TABLE_STYLES)
        for part, data, ext in media_bytes:
            pkg.ct.default(ext, _opc.IMAGE_CT[ext])
            pkg.add_part(part, data)
        if macro:
            vb, vba_real = _opc.vba_project_bin("powerpoint", module_code=vba_code)
            pkg.ct.default("bin", _opc.CT_VBA)
            pkg.add_part("ppt/vbaProject.bin", vb)

        # 属性
        words = len(_WORD_RE.findall("\n".join(t for s in slides_meta for t in s["texts"])))
        n_notes = sum(1 for s in self.slides if s.notes)
        n_hidden = sum(1 for s in self.slides if s.hidden)
        core = _opc.core_xml(title=props["title"], subject=props["subject"], creator=props["creator"],
                             keywords=props["keywords"], description=props["description"],
                             last_modified_by=props["last_modified_by"], revision=int(props["revision"]),
                             created=props["created"] or self.dt, modified=props["modified"] or props["created"] or self.dt,
                             category=props["category"], content_status=props["content_status"])
        pkg.add_core_app(core, self._app_xml(words, n_paras, n_notes, n_hidden))
        prop_texts = {}
        for k in ("title", "subject", "creator", "keywords", "description", "last_modified_by", "category",
                  "content_status", "company", "manager"):
            v = props[k]
            if k == "last_modified_by" and not v:
                v = props["creator"]
            if v:
                prop_texts[k] = str(v)
        for k, v in prop_texts.items():
            texts.append(v)
            locations.append((v, "docProps/%s.xml:%s" % ("app" if k in ("company", "manager") else "core", k)))
        for s in self.slides:  # app.xml TitlesOfParts 中的幻灯片标题（与标题重复，只记位置）
            if s.title:
                locations.append((s.title.replace("\n", " "), "docProps/app.xml:TitlesOfParts"))

        data = pkg.to_bytes()
        if marker_added:
            self.slides[0].shapes = [x for x in self.slides[0].shapes
                                     if not (x[0] == "textbox" and x[1].get("name") == "fmtkit-marker")]
        for s in self.slides:
            if hasattr(s, "_rid_cache"):
                del s._rid_cache  # type: ignore[attr-defined]
        art = Artifact(data=data, texts=texts, ext="pptm" if macro else "pptx", meta={
            "slides": slides_meta,
            "hidden_slides": [s.number for s in self.slides if s.hidden],
            "hidden_texts": hidden_texts,
            "notes_texts": notes_texts,
            "property_texts": prop_texts,
            "text_locations": locations,
            "macro": bool(macro),
            "vba_real": vba_real,
            "marker_added": marker_added,
            "parts": sorted(list(pkg.parts) + ["[Content_Types].xml", "_rels/.rels"]),
        })
        save(art, path)
        return art


# ---------------------------------------------------------------------------
# 便捷函数
# ---------------------------------------------------------------------------
_SLIDE_KEYS = {"title", "body", "bullets", "table", "table_merges", "table_pos", "col_widths", "image",
               "image_pos", "image_descr", "notes", "hidden", "layout"}


def make_pptx(slides: Sequence[dict], *, macro: bool = False, properties: Optional[dict] = None,
              path=None, dt: Optional[_dt.datetime] = None, vba_code: Optional[str] = None,
              **builder_kwargs) -> Artifact:
    """一次性生成 pptx（或 macro=True 时 pptm）。

    参数：
      slides      幻灯片字典列表，键同 PptxBuilder.slide() 的参数（title/body/bullets/table/table_merges/
                  table_pos/col_widths/image/image_pos/image_descr/notes/hidden/layout），
                  另可带 "text_boxes": [(text, x, y, w, h), ...] 与 "pictures": [(bytes, (x,y,w,h)), ...]
      macro       True 生成 pptm
      properties  文档属性字典，键同 PptxBuilder.properties()
      path        给出时同时写盘
      dt          默认时间
      vba_code    宏模块源码（仅 macro=True）
      builder_kwargs  其余参数传给 PptxBuilder（slide_size、ea_font、marker 等）
    返回：Artifact（见 PptxBuilder.build）

    示例：
      art = make_pptx([{"title": "封面", "layout": "title", "body": ["副标题"]},
                       {"title": "要点", "body": ["a", (1, "b")], "notes": "备注"}],
                      properties={"creator": "李四"})
    """
    b = PptxBuilder(dt=dt, **builder_kwargs)
    for spec in slides:
        spec = dict(spec)
        boxes = spec.pop("text_boxes", [])
        pics = spec.pop("pictures", [])
        unknown = set(spec) - _SLIDE_KEYS
        if unknown:
            raise ValueError("未知的幻灯片键：%s" % ", ".join(sorted(unknown)))
        s = b.slide(**spec)
        for tb in boxes:
            b.text_box(s, *tb)
        for p in pics:
            b.picture(s, p[0], pos=p[1] if len(p) > 1 else None, descr=p[2] if len(p) > 2 else "")
    if properties:
        b.properties(**properties)
    return b.build(macro=macro, path=path, vba_code=vba_code)


def make_pptm(slides: Sequence[dict], **kwargs) -> Artifact:
    """make_pptx(..., macro=True) 的简写，生成启用宏的 pptm。参数同 make_pptx。"""
    kwargs["macro"] = True
    return make_pptx(slides, **kwargs)
