"""docx / docm 写入器（WordprocessingML，ECMA-376 第 1 部分第 17 章）。

只依赖 Python 标准库。生成的包包含 Word 打开所需的全部部件：
[Content_Types].xml、_rels/.rels、word/document.xml、word/styles.xml（Normal、Title、Subtitle、
Heading1~6、Hyperlink、批注、页眉页脚、表格、列表等样式）、word/settings.xml、word/fontTable.xml、
word/webSettings.xml、docProps/core.xml、docProps/app.xml，以及按需生成的 comments.xml、
numbering.xml、header*.xml、footer*.xml、media/*、docProps/custom.xml、vbaProject.bin。

支持的特征：
  标题与正文段落；run 级样式（加粗、斜体、下划线、删除线、颜色、字号、西文/东亚字体、隐藏 w:vanish、
  高亮、上下标）；表格（表头行、gridSpan 横向合并、vMerge 纵向合并）；批注（comments.xml +
  commentRangeStart/End + commentReference，可锚定整段或段内若干 run）；修订（w:ins / w:del，
  带作者与日期，可段内或整段）；页眉页脚（default / first / even，可带 PAGE 页码域）；
  内嵌图片（inline drawing，PNG / JPEG / GIF / BMP 字节）；超链接（含 UNC 路径，TargetMode="External"）；
  远程模板引用（settings.xml 的 w:attachedTemplate）；项目符号 / 编号列表；分页符；
  core / app / custom 文档属性；docm 宏启用文档（正确的主部件内容类型 + word/vbaProject.bin）。

典型用法：
    from fmtkit.ooxml import docx as D
    b = D.DocxBuilder(author="张伟")
    b.heading("网络运维交接说明", 0)
    b.paragraph(["核心交换机管理口令见批注：", D.Comment("10.20.0.1", "口令 Fake@2024")])
    b.table([["设备", "地址"], ["核心交换机", "10.20.0.1"]])
    b.footer("内部资料 TEST SAMPLE - FICTIONAL DATA", page_number=True)
    art = b.build()            # docx
    art_m = b.build(macro=True)  # docm
"""
from __future__ import annotations

import datetime as _dt
import re
from dataclasses import dataclass, field
from typing import Any, Iterable, Optional, Sequence, Union

from ..common import (DEFAULT_DT, TEST_MARKER, TEST_MARKER_LINE, XML_DECL, Artifact, save, w3cdtf,
                      xml_attr, xml_escape)
from . import _opc

__all__ = [
    "DocxBuilder", "make_docx", "DocxRun", "DocxIns", "DocxDel", "DocxLink", "DocxComment",
    "DocxImage", "DocxField", "CT_DOCX_MAIN", "CT_DOCM_MAIN",
]

# ---------------------------------------------------------------------------
# 命名空间、关系类型、内容类型
# ---------------------------------------------------------------------------
NS_W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
NS_R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NS_WP = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
NS_A = "http://schemas.openxmlformats.org/drawingml/2006/main"
NS_PIC = "http://schemas.openxmlformats.org/drawingml/2006/picture"

_ROOT_NS = ('xmlns:w="%s" xmlns:r="%s" xmlns:wp="%s" xmlns:a="%s" xmlns:pic="%s"'
            % (NS_W, NS_R, NS_WP, NS_A, NS_PIC))

R = _opc.R_OFFICE
RT_SETTINGS = R + "/settings"
RT_FONTTABLE = R + "/fontTable"
RT_WEBSETTINGS = R + "/webSettings"
RT_NUMBERING = R + "/numbering"
RT_HEADER = R + "/header"
RT_FOOTER = R + "/footer"
RT_ATTACHED_TEMPLATE = R + "/attachedTemplate"

_WML = "application/vnd.openxmlformats-officedocument.wordprocessingml."
CT_DOCX_MAIN = _WML + "document.main+xml"
CT_DOCM_MAIN = "application/vnd.ms-word.document.macroEnabled.main+xml"
CT_STYLES = _WML + "styles+xml"
CT_SETTINGS = _WML + "settings+xml"
CT_FONTTABLE = _WML + "fontTable+xml"
CT_WEBSETTINGS = _WML + "webSettings+xml"
CT_COMMENTS = _WML + "comments+xml"
CT_NUMBERING = _WML + "numbering+xml"
CT_HEADER = _WML + "header+xml"
CT_FOOTER = _WML + "footer+xml"
CT_CUSTOM = "application/vnd.openxmlformats-officedocument.custom-properties+xml"

EMU_PER_CM = 360000
EMU_PER_TWIP = 635
TWIPS_PER_CM = 1440 / 2.54

# A4，左右 3.17 cm、上下 2.54 cm（中文版 Word 默认）
PAGE_W, PAGE_H = 11906, 16838
MARGIN_LR, MARGIN_TB = 1800, 1440

_FONT_INFO = {
    # name: (altName, panose1, charset, family, pitch)
    "Times New Roman": (None, "02020603050405020304", "00", "roman", "variable"),
    "宋体": ("SimSun", "02010600030101010101", "86", "auto", "variable"),
    "SimSun": ("宋体", "02010600030101010101", "86", "auto", "variable"),
    "Microsoft YaHei": ("微软雅黑", "020B0503020204020204", "86", "swiss", "variable"),
    "微软雅黑": ("Microsoft YaHei", "020B0503020204020204", "86", "swiss", "variable"),
    "黑体": ("SimHei", "02010609060101010101", "86", "modern", "fixed"),
    "楷体": ("KaiTi", "02010609060101010101", "86", "modern", "fixed"),
    "仿宋": ("FangSong", "02010609060101010101", "86", "modern", "fixed"),
    "Calibri": (None, "020F0502020204030204", "00", "swiss", "variable"),
    "Arial": (None, "020B0604020202020204", "00", "swiss", "variable"),
    "Courier New": (None, "02070309020205020404", "00", "modern", "fixed"),
    "Consolas": (None, "020B0609020204030204", "00", "modern", "fixed"),
}

_HEADING_SZ = {1: 44, 2: 32, 3: 30, 4: 28, 5: 28, 6: 24}  # 半磅
_HIGHLIGHTS = {"black", "blue", "cyan", "green", "magenta", "red", "yellow", "white", "darkBlue",
               "darkCyan", "darkGreen", "darkMagenta", "darkRed", "darkYellow", "darkGray",
               "lightGray", "none"}


def _wdate(dt: Optional[_dt.datetime]) -> str:
    """批注 / 修订的 w:date。

    与 Word 的实际行为一致：naive 时间直接按本地时间写出并加 Z（Word 就是这么存的）；
    带时区的时间换算为 UTC。
    """
    dt = DEFAULT_DT if dt is None else dt
    if dt.tzinfo is not None:
        dt = dt.astimezone(_dt.timezone.utc)
    return dt.strftime("%Y-%m-%dT%H:%M:%SZ")


# ---------------------------------------------------------------------------
# 段内（inline）元素
# ---------------------------------------------------------------------------
_FMT_KEYS = ("style", "font", "east_asia_font", "bold", "italic", "underline", "strike", "hidden",
             "color", "size", "highlight", "vert_align")


@dataclass
class DocxRun:
    """一个带格式的文字 run。

    text            文字；"\\n" 写成换行符 w:br，"\\t" 写成制表符 w:tab
    bold/italic     加粗 / 斜体（True/False；None 表示继承段落设置）
    underline       下划线：True（single）或 Word 的下划线类型字符串（"double"、"wave" 等）
    strike          删除线（格式，不是修订）
    hidden          隐藏文字（w:vanish）：文件里存在，Word 默认不显示、不打印
    color           文字颜色，6 位十六进制（"C00000" 或 "#C00000"）
    size            字号（磅，如 10.5、12）
    font            西文字体（w:ascii/w:hAnsi/w:cs）
    east_asia_font  东亚字体（w:eastAsia，如 "宋体"、"Microsoft YaHei"、"黑体"）
    highlight       高亮颜色（Word 的 ST_HighlightColor，如 "yellow"）
    vert_align      "superscript" 或 "subscript"
    style           字符样式 id（如 "Hyperlink"）
    """

    text: str
    bold: Optional[bool] = None
    italic: Optional[bool] = None
    underline: Union[bool, str, None] = None
    strike: Optional[bool] = None
    hidden: Optional[bool] = None
    color: Optional[str] = None
    size: Optional[float] = None
    font: Optional[str] = None
    east_asia_font: Optional[str] = None
    highlight: Optional[str] = None
    vert_align: Optional[str] = None
    style: Optional[str] = None

    def fmt(self) -> dict:
        return {k: getattr(self, k) for k in _FMT_KEYS if getattr(self, k) is not None}


@dataclass
class DocxIns:
    """修订：插入（w:ins）。

    content  插入的内容：str / DocxRun / DocxImage 或它们的列表
    author   修订作者（默认取 DocxBuilder.author）
    dt       修订时间（默认 DocxBuilder.dt）
    """

    content: Any
    author: Optional[str] = None
    dt: Optional[_dt.datetime] = None


@dataclass
class DocxDel:
    """修订：删除（w:del，文字写成 w:delText）。

    content  被删除的内容：str / DocxRun 或它们的列表
    author   修订作者（默认取 DocxBuilder.author）
    dt       修订时间（默认 DocxBuilder.dt）
    """

    content: Any
    author: Optional[str] = None
    dt: Optional[_dt.datetime] = None


@dataclass
class DocxLink:
    """外部超链接（w:hyperlink + 关系 TargetMode="External"）。

    content  链接文字：str / DocxRun 或其列表（默认套用 Hyperlink 字符样式）
    url      目标地址，原样写入关系 Target。UNC 路径按 Word 的写法传
             "file:///\\\\fs01.corp.example\\share\\a.xlsx"，也可直接传 "\\\\server\\share\\x"
             （会自动补成 file:///\\\\server\\...）
    tooltip  鼠标悬停提示（w:tooltip），可选
    """

    content: Any
    url: str = ""
    tooltip: Optional[str] = None


@dataclass
class DocxComment:
    """批注：把 content 用 commentRangeStart/End 包起来，并在其后放 commentReference。

    content   被批注锚定的段内内容（str / DocxRun / DocxIns / DocxDel / DocxLink / DocxImage 或列表）
    text      批注正文（"\\n" 分段）
    author    批注作者（默认 DocxBuilder.author）
    initials  作者缩写（默认取作者第一个字符）
    dt        批注时间（默认 DocxBuilder.dt）
    """

    content: Any
    text: str = ""
    author: Optional[str] = None
    initials: Optional[str] = None
    dt: Optional[_dt.datetime] = None


@dataclass
class DocxImage:
    """内嵌图片（inline drawing）。

    data       图片字节（PNG / JPEG / GIF / BMP，按魔数识别）
    width_cm   显示宽度（厘米）；只给宽度时按像素比例算高度；都不给时按 96 dpi，且不超过版心宽度
    height_cm  显示高度（厘米），可选
    name       图片名称（wp:docPr/@name），默认 "图片 N"
    descr      替代文字（wp:docPr/@descr），会计入 texts
    """

    data: bytes
    width_cm: Optional[float] = None
    height_cm: Optional[float] = None
    name: Optional[str] = None
    descr: Optional[str] = None


@dataclass
class DocxField:
    """简单域（w:fldSimple），如页码 DocxField("PAGE", "1")、DocxField("NUMPAGES", "1")。

    instr   域代码（不含花括号）
    result  缓存的域结果文字（Word 打开后会重新计算）
    """

    instr: str
    result: str = ""


# 便于书写的短别名（不进入 __all__，避免与 xlsx/pptx 的名字冲突）
Run = DocxRun
Ins = DocxIns
Del = DocxDel
Link = DocxLink
Comment = DocxComment
Image = DocxImage
Field = DocxField

Inline = Union[str, DocxRun, DocxIns, DocxDel, DocxLink, DocxComment, DocxImage, DocxField]


def _items(content) -> list:
    if content is None:
        return []
    if isinstance(content, (list, tuple)):
        out = []
        for c in content:
            out.extend(_items(c))
        return out
    if isinstance(content, (int, float)) and not isinstance(content, bool):
        return [str(content)]
    return [content]


# ---------------------------------------------------------------------------
# 块级元素（内部）
# ---------------------------------------------------------------------------
@dataclass
class _Para:
    items: list
    style: Optional[str] = None
    align: Optional[str] = None
    fmt: dict = field(default_factory=dict)
    comment: Optional[dict] = None
    numpr: Optional[tuple] = None          # (list_index, level)
    keep_next: bool = False
    page_break_before: bool = False
    hidden: bool = False
    revision: Optional[tuple] = None       # ("ins"|"del", author, dt)
    indent_first_chars: Optional[int] = None


@dataclass
class _Table:
    rows: list
    merges: list
    header: bool
    col_widths: Optional[list]
    style: str
    align: Optional[str]
    borders: bool


@dataclass
class _PageBreak:
    pass


def _norm_align(a: Optional[str]) -> Optional[str]:
    if a is None:
        return None
    a = {"justify": "both", "centre": "center"}.get(a, a)
    if a not in ("left", "center", "right", "both", "distribute"):
        raise ValueError("align 只能是 left/center/right/both/distribute：%r" % a)
    return a


def _norm_color(c: str) -> str:
    c = c.lstrip("#").upper()
    if not re.fullmatch(r"[0-9A-F]{6}", c):
        raise ValueError("颜色必须是 6 位十六进制：%r" % c)
    return c


def _clean(s) -> str:
    """去掉 XML 1.0 不允许的控制字符（与 xml_escape 的过滤一致），使 texts 与文件内容一致。"""
    return "".join(ch for ch in str(s) if ch in "\t\n\r" or ord(ch) >= 0x20)


def _text_xml(text: str, tag: str = "w:t") -> str:
    text = str(text).replace("\r\n", "\n").replace("\r", "\n")
    out = []
    for i, line in enumerate(text.split("\n")):
        if i:
            out.append("<w:br/>")
        for j, seg in enumerate(line.split("\t")):
            if j:
                out.append("<w:tab/>")
            if seg:
                out.append('<%s xml:space="preserve">%s</%s>' % (tag, xml_escape(seg), tag))
    return "".join(out)


def _rpr_inner(f: dict, ctx: "_Ctx") -> str:
    p = []
    if f.get("style"):
        p.append('<w:rStyle w:val="%s"/>' % xml_attr(f["style"]))
    font, ea = f.get("font"), f.get("east_asia_font")
    if font or ea:
        attrs = []
        if font:
            ctx.use_font(font)
            attrs.append('w:ascii="%s" w:hAnsi="%s" w:cs="%s"' % ((xml_attr(font),) * 3))
        if ea:
            ctx.use_font(ea)
            attrs.append('w:eastAsia="%s"' % xml_attr(ea))
        p.append("<w:rFonts %s/>" % " ".join(attrs))
    for key, tags in (("bold", ("w:b", "w:bCs")), ("italic", ("w:i", "w:iCs"))):
        v = f.get(key)
        if v is not None:
            p.extend(("<%s/>" % t) if v else ('<%s w:val="0"/>' % t) for t in tags)
    if f.get("strike") is not None:
        p.append("<w:strike/>" if f["strike"] else '<w:strike w:val="0"/>')
    if f.get("hidden"):
        p.append("<w:vanish/>")
    if f.get("color"):
        p.append('<w:color w:val="%s"/>' % _norm_color(f["color"]))
    if f.get("size"):
        hp = int(round(float(f["size"]) * 2))
        p.append('<w:sz w:val="%d"/><w:szCs w:val="%d"/>' % (hp, hp))
    if f.get("highlight"):
        if f["highlight"] not in _HIGHLIGHTS:
            raise ValueError("highlight 取值不合法：%r" % f["highlight"])
        p.append('<w:highlight w:val="%s"/>' % f["highlight"])
    u = f.get("underline")
    if u:
        p.append('<w:u w:val="%s"/>' % ("single" if u is True else xml_attr(u)))
    elif u is False:
        p.append('<w:u w:val="none"/>')
    if f.get("vert_align"):
        if f["vert_align"] not in ("superscript", "subscript", "baseline"):
            raise ValueError("vert_align 只能是 superscript/subscript/baseline")
        p.append('<w:vertAlign w:val="%s"/>' % f["vert_align"])
    return "".join(p)


def _rpr_xml(f: dict, ctx: "_Ctx") -> str:
    inner = _rpr_inner(f, ctx)
    return "<w:rPr>%s</w:rPr>" % inner if inner else ""


# ---------------------------------------------------------------------------
# 渲染上下文
# ---------------------------------------------------------------------------
class _Ctx:
    def __init__(self, b: "DocxBuilder", pkg: _opc.Package):
        self.b = b
        self.pkg = pkg
        self.rels: Optional[_opc.Rels] = None
        self.part = ""
        self.where = "body"
        self.ann = 0
        self.docpr = 0
        self.comments: list = []
        self.revisions: list = []
        self.hidden: list = []
        self.links: list = []
        self.images: list = []
        self.media: dict = {}          # bytes -> part name
        self.part_media: dict = {}     # (part, media) -> rId
        self.labeled: list = []        # [(kind, text)]
        self.fonts: list = []
        self.nums: list = []           # [(numId, abstractId, restart)]
        self.list_nums: dict = {}      # list_index -> numId

    def next_ann(self) -> int:
        i = self.ann
        self.ann += 1
        return i

    def use_font(self, name: str):
        if name and name not in self.fonts:
            self.fonts.append(name)

    def label(self, kind: str, text: str):
        if text:
            self.labeled.append((kind, text))

    def num_for(self, list_index: int, numbered: bool) -> int:
        if list_index not in self.list_nums:
            nid = len(self.nums) + 1
            self.nums.append((nid, 1 if numbered else 0, numbered))
            self.list_nums[list_index] = nid
        return self.list_nums[list_index]

    def media_rid(self, data: bytes) -> tuple:
        ext = _opc.sniff_image_ext(data)
        if data not in self.media:
            name = "media/image%d.%s" % (len(self.media) + 1, ext)
            self.media[data] = name
            self.pkg.add_part("word/" + name, data)
            self.pkg.ct.default(ext, _opc.IMAGE_CT[ext])
        name = self.media[data]
        key = (self.part, name)
        if key not in self.part_media:
            self.part_media[key] = self.rels.add(_opc.RT_IMAGE, name)
        return self.part_media[key], name, ext


# ---------------------------------------------------------------------------
# 构建器
# ---------------------------------------------------------------------------
class DocxBuilder:
    """Word 文档构建器：按调用顺序追加块（段落、标题、表格、图片……），build() 输出 Artifact。

    同一个构建器可以多次 build（例如分别输出 docx 与 docm），每次输出都是确定的。
    方法均返回 self，可链式调用。
    """

    def __init__(self, *, dt: Optional[_dt.datetime] = None, author: str = "示例用户",
                 east_asia_font: str = "宋体", latin_font: str = "Times New Roman",
                 heading_east_asia_font: str = "Microsoft YaHei", font_size: float = 10.5,
                 landscape: bool = False, track_revisions: bool = False):
        """参数：
        dt                      默认时间（文档属性、批注、修订、zip 条目时间），默认 DEFAULT_DT
        author                  默认作者（core.xml dc:creator、批注与修订作者的默认值）
        east_asia_font          正文东亚字体（docDefaults 的 w:eastAsia），默认 "宋体"
        latin_font              正文西文字体，默认 "Times New Roman"
        heading_east_asia_font  标题样式（Title/Heading*）的东亚字体，默认 "Microsoft YaHei"
        font_size               正文字号（磅），默认 10.5（五号）
        landscape               True 为 A4 横向
        track_revisions         True 时在 settings.xml 写 w:trackRevisions（打开即处于修订模式）
        """
        self.dt = dt or DEFAULT_DT
        self.author = author
        self.east_asia_font = east_asia_font
        self.latin_font = latin_font
        self.heading_east_asia_font = heading_east_asia_font
        self.font_size = font_size
        self.landscape = landscape
        self.track_revisions = track_revisions
        self.blocks: list = []
        self.headers: dict = {}   # kind -> content
        self.footers: dict = {}   # kind -> (content, page_number)
        self.props: dict = {}
        self.custom_props: dict = {}
        self.template_url: Optional[str] = None
        self._lists = 0

    # ---- 版心 ----
    @property
    def text_width_twips(self) -> int:
        return (PAGE_H if self.landscape else PAGE_W) - 2 * MARGIN_LR

    # ---- 段落类 ----
    def paragraph(self, content: Any = "", *, style: Optional[str] = None, align: Optional[str] = None,
                  bold: Optional[bool] = None, italic: Optional[bool] = None,
                  underline: Union[bool, str, None] = None, strike: Optional[bool] = None,
                  color: Optional[str] = None, size: Optional[float] = None, font: Optional[str] = None,
                  east_asia_font: Optional[str] = None, hidden: Optional[bool] = None,
                  highlight: Optional[str] = None, comment: Union[str, dict, None] = None,
                  keep_next: bool = False, page_break_before: bool = False,
                  indent_first_chars: Optional[int] = None) -> "DocxBuilder":
        """追加一个段落。

        content     段落内容：str，或 str / DocxRun / DocxIns / DocxDel / DocxLink / DocxComment /
                    DocxImage / DocxField 组成的列表
        style       段落样式 id（"Normal"、"Heading1"、"Title"、"Quote" 等，需是 styles.xml 中已定义的）
        align       left / center / right / both（两端对齐）/ distribute
        bold … highlight  段落内所有 run 的默认格式（run 自己的设置优先），含义见 DocxRun
        hidden      True 时整段文字隐藏（所有 run 加 w:vanish）。段落标记不隐藏——隐藏的段落标记会让
                    Word/LibreOffice 把本段与下一段合并显示，常导致下一段样式错乱；代价是显示时留一个空段
        comment     批注整段：批注正文 str，或 dict(text=, author=, initials=, dt=)
        keep_next   与下段同页
        page_break_before  段前分页
        indent_first_chars 首行缩进字符数（如 2 表示首行缩进 2 字符，w:firstLineChars=200）
        """
        fmt = {k: v for k, v in dict(bold=bold, italic=italic, underline=underline, strike=strike,
                                     color=color, size=size, font=font, east_asia_font=east_asia_font,
                                     hidden=hidden, highlight=highlight).items() if v is not None}
        if isinstance(comment, str):
            comment = {"text": comment}
        self.blocks.append(_Para(_items(content), style=style, align=_norm_align(align), fmt=fmt,
                                 comment=comment, keep_next=keep_next,
                                 page_break_before=page_break_before, hidden=bool(hidden),
                                 indent_first_chars=indent_first_chars))
        return self

    def heading(self, content: Any, level: int = 1, **kw) -> "DocxBuilder":
        """追加标题。level=0 使用 Title 样式，1~6 使用 Heading1~Heading6。其余关键字同 paragraph()。"""
        if not 0 <= int(level) <= 6:
            raise ValueError("level 必须在 0~6 之间")
        kw.setdefault("keep_next", True)
        return self.paragraph(content, style="Title" if level == 0 else "Heading%d" % level, **kw)

    def title(self, content: Any, **kw) -> "DocxBuilder":
        """追加文档标题（Title 样式），等同 heading(content, 0)。"""
        return self.heading(content, 0, **kw)

    def subtitle(self, content: Any, **kw) -> "DocxBuilder":
        """追加副标题（Subtitle 样式）。"""
        return self.paragraph(content, style="Subtitle", **kw)

    def insertion(self, content: Any, *, author: Optional[str] = None, dt: Optional[_dt.datetime] = None,
                  style: Optional[str] = None, **kw) -> "DocxBuilder":
        """追加一个"整段插入"的修订段落（段内文字在 w:ins 中，段落标记也标为插入）。

        content  段落内容（str / DocxRun 或其列表）
        author   修订作者；dt 修订时间
        style 与其余关键字同 paragraph()
        """
        self.paragraph(content, style=style, **kw)
        self.blocks[-1].revision = ("ins", author, dt)
        return self

    def deletion(self, content: Any, *, author: Optional[str] = None, dt: Optional[_dt.datetime] = None,
                 style: Optional[str] = None, **kw) -> "DocxBuilder":
        """追加一个"整段删除"的修订段落（文字写成 w:delText，段落标记也标为删除）。

        参数同 insertion()。段内局部删除请在 paragraph() 里使用 DocxDel。
        """
        self.paragraph(content, style=style, **kw)
        self.blocks[-1].revision = ("del", author, dt)
        return self

    def bullets(self, items: Sequence[Any], *, numbered: bool = False) -> "DocxBuilder":
        """追加项目符号列表（numbered=True 为 1. 2. 3. 编号列表，每次调用重新从 1 开始）。

        items  每项为段落内容（str / 段内元素列表），或 (内容, 级别) 二元组，级别 0~2
        """
        self._lists += 1
        idx = self._lists
        for it in items:
            level = 0
            if isinstance(it, tuple) and len(it) == 2 and isinstance(it[1], int):
                it, level = it
            if not 0 <= level <= 2:
                raise ValueError("列表级别只能是 0~2")
            p = _Para(_items(it), style="ListParagraph")
            p.numpr = (idx, level, numbered)
            self.blocks.append(p)
        return self

    def numbered(self, items: Sequence[Any]) -> "DocxBuilder":
        """追加编号列表，等同 bullets(items, numbered=True)。"""
        return self.bullets(items, numbered=True)

    def hyperlink(self, text: Any, url: str, *, prefix: Any = None, suffix: Any = None,
                  tooltip: Optional[str] = None, **kw) -> "DocxBuilder":
        """追加一个包含超链接的段落：prefix + 链接 + suffix。

        text     链接文字；url 目标（http(s)、mailto:、file:///\\\\server\\share\\... 等）
        prefix / suffix  链接前后的普通内容，可选
        tooltip  悬停提示；其余关键字同 paragraph()
        """
        return self.paragraph(_items(prefix) + [DocxLink(text, url, tooltip)] + _items(suffix), **kw)

    def image(self, data: bytes, *, width_cm: Optional[float] = None, height_cm: Optional[float] = None,
              descr: Optional[str] = None, name: Optional[str] = None, align: str = "center",
              caption: Optional[str] = None) -> "DocxBuilder":
        """追加一个只含图片的段落（inline drawing）。

        data      PNG / JPEG / GIF / BMP 字节
        width_cm / height_cm  显示尺寸（厘米），见 DocxImage
        descr     替代文字；name 图片名称
        align     段落对齐，默认居中
        caption   图片下方的题注文字（Caption 样式），可选
        """
        self.paragraph([DocxImage(data, width_cm, height_cm, name, descr)], align=align)
        if caption:
            self.paragraph(caption, style="Caption", align=align)
        return self

    def page_break(self) -> "DocxBuilder":
        """插入分页符（单独一个段落，内含 w:br w:type="page"）。"""
        self.blocks.append(_PageBreak())
        return self

    def table(self, rows: Sequence[Sequence[Any]], *, merges: Iterable[tuple] = (), header: bool = True,
              col_widths_cm: Optional[Sequence[float]] = None, style: str = "TableGrid",
              align: Optional[str] = None, borders: bool = True) -> "DocxBuilder":
        """追加表格。

        rows     二维列表；单元格可以是 str（"\\n" 分段）、数字、None、DocxRun 或段内元素列表。
                 行长不足时补空单元格。
        merges   合并区域列表，每项 (首行, 首列, 末行, 末列)，0 起、含两端，按逻辑网格坐标。
                 横向跨列写 w:gridSpan，纵向跨行写 w:vMerge restart/continue。区域内只有左上角
                 单元格的内容会写入文件，其余被覆盖单元格的内容被忽略（不计入 texts）。
        header   True 时第一行为表头（w:tblHeader 重复标题行、加粗、灰底）
        col_widths_cm  各列宽度（厘米）；默认平分版心宽度
        style    表格样式 id，默认 "TableGrid"（网格线）
        align    表格对齐 left/center/right
        borders  True 时在表格属性里直接写单线边框（不依赖样式也能看到网格线）
        """
        rows = [list(r) for r in rows]
        if not rows:
            raise ValueError("表格至少要有一行")
        ncols = max(len(r) for r in rows)
        if ncols == 0:
            raise ValueError("表格至少要有一列")
        for r in rows:
            r.extend([None] * (ncols - len(r)))
        ms = []
        taken = {}
        for m in merges:
            r0, c0, r1, c1 = (int(x) for x in m)
            if not (0 <= r0 <= r1 < len(rows) and 0 <= c0 <= c1 < ncols):
                raise ValueError("合并区域超出表格范围：%r" % (m,))
            if r0 == r1 and c0 == c1:
                continue
            for rr in range(r0, r1 + 1):
                for cc in range(c0, c1 + 1):
                    if (rr, cc) in taken:
                        raise ValueError("合并区域重叠：%r" % (m,))
                    taken[(rr, cc)] = len(ms)
            ms.append((r0, c0, r1, c1))
        widths = None
        if col_widths_cm is not None:
            if len(col_widths_cm) != ncols:
                raise ValueError("col_widths_cm 长度必须等于列数 %d" % ncols)
            widths = [int(round(w * TWIPS_PER_CM)) for w in col_widths_cm]
        self.blocks.append(_Table(rows, ms, header, widths, style, _norm_align(align), borders))
        return self

    # ---- 页眉页脚 ----
    def header(self, content: Any, kind: str = "default") -> "DocxBuilder":
        """设置页眉。

        content  str（"\\n" 分段）或段内元素列表（可含 DocxImage、DocxLink、DocxIns/DocxDel；不可含批注）
        kind     "default"（默认）、"first"（首页，自动写 w:titlePg）、"even"（偶数页，自动写 evenAndOddHeaders）
        """
        if kind not in ("default", "first", "even"):
            raise ValueError("kind 只能是 default/first/even")
        self.headers[kind] = content
        return self

    def footer(self, content: Any, kind: str = "default", *, page_number: bool = False) -> "DocxBuilder":
        """设置页脚。参数同 header()；page_number=True 时在末段追加 "第 {PAGE} 页"（PAGE 域）。"""
        if kind not in ("default", "first", "even"):
            raise ValueError("kind 只能是 default/first/even")
        self.footers[kind] = (content, page_number)
        return self

    # ---- 属性与模板 ----
    def properties(self, *, title: Optional[str] = None, subject: Optional[str] = None,
                   author: Optional[str] = None, keywords: Optional[str] = None,
                   description: Optional[str] = None, last_modified_by: Optional[str] = None,
                   category: Optional[str] = None, content_status: Optional[str] = None,
                   company: Optional[str] = None, manager: Optional[str] = None,
                   revision: Optional[int] = None, created: Optional[_dt.datetime] = None,
                   modified: Optional[_dt.datetime] = None, template: Optional[str] = None,
                   total_time: Optional[int] = None, custom: Optional[dict] = None) -> "DocxBuilder":
        """设置文档属性（可多次调用，后设覆盖前设）。

        title/subject/author(dc:creator)/keywords/description(备注)/last_modified_by/category/
        content_status/revision/created/modified → docProps/core.xml
        company/manager/template（模板文件名，如 "Normal.dotm"）/total_time（编辑总分钟数）
        → docProps/app.xml
        custom  自定义属性 {名称: 值} → docProps/custom.xml；值可为 str/int/float/bool/datetime
        created/modified 默认 DocxBuilder.dt；author 默认 DocxBuilder.author；
        last_modified_by 默认同 author。
        """
        for k, v in dict(title=title, subject=subject, author=author, keywords=keywords,
                         description=description, last_modified_by=last_modified_by, category=category,
                         content_status=content_status, company=company, manager=manager,
                         revision=revision, created=created, modified=modified, template=template,
                         total_time=total_time).items():
            if v is not None:
                self.props[k] = v
        if custom:
            self.custom_props.update(custom)
        return self

    def attached_template(self, url: str) -> "DocxBuilder":
        """设置远程模板引用：settings.xml 写 w:attachedTemplate r:id，关系类型 .../attachedTemplate，
        TargetMode="External"。url 例："https://templates.example.com/corp/report.dotm"。
        同时 app.xml 的 Template 默认取 url 的文件名。"""
        self.template_url = url
        return self

    # =====================================================================
    # 渲染
    # =====================================================================
    def _inline(self, it, ctx: _Ctx, fmt: dict, acc: list) -> str:
        if isinstance(it, str):
            return self._run(DocxRun(it), ctx, fmt, acc)
        if isinstance(it, DocxRun):
            return self._run(it, ctx, fmt, acc)
        if isinstance(it, DocxIns):
            rid = ctx.next_ann()
            sub: list = []
            inner = []
            for x in _items(it.content):
                if isinstance(x, (str, DocxRun)):
                    inner.append(self._run(x if isinstance(x, DocxRun) else DocxRun(x), ctx, fmt, sub))
                elif isinstance(x, DocxImage):
                    inner.append(self._image(x, ctx, fmt))
                else:
                    raise TypeError("DocxIns 内只能放 str / DocxRun / DocxImage")
            text = "".join(sub)
            acc.append(text)
            author = it.author or self.author
            date = _wdate(it.dt or self.dt)
            ctx.revisions.append({"type": "ins", "id": rid, "author": author, "date": date, "text": text,
                                  "part": ctx.part})
            return '<w:ins w:id="%d" w:author="%s" w:date="%s">%s</w:ins>' % (
                rid, xml_attr(author), date, "".join(inner))
        if isinstance(it, DocxDel):
            rid = ctx.next_ann()
            sub = []
            inner = []
            for x in _items(it.content):
                if isinstance(x, (str, DocxRun)):
                    inner.append(self._run(x if isinstance(x, DocxRun) else DocxRun(x), ctx, fmt, sub,
                                           deleted=True))
                else:
                    raise TypeError("DocxDel 内只能放 str / DocxRun")
            text = "".join(sub)
            author = it.author or self.author
            date = _wdate(it.dt or self.dt)
            ctx.revisions.append({"type": "del", "id": rid, "author": author, "date": date, "text": text,
                                  "part": ctx.part})
            ctx.label("deleted", text)
            return '<w:del w:id="%d" w:author="%s" w:date="%s">%s</w:del>' % (
                rid, xml_attr(author), date, "".join(inner))
        if isinstance(it, DocxLink):
            url = it.url
            if url.startswith("\\\\"):
                url = "file:///" + url
            if not url:
                raise ValueError("DocxLink.url 不能为空")
            rid = ctx.rels.add(_opc.RT_HYPERLINK, url, external=True)
            sub = []
            inner = []
            for x in _items(it.content):
                if isinstance(x, str):
                    x = DocxRun(x)
                if not isinstance(x, DocxRun):
                    raise TypeError("DocxLink 内只能放 str / DocxRun")
                f2 = dict(fmt)
                if x.style is None:
                    f2["style"] = "Hyperlink"
                inner.append(self._run(x, ctx, f2, sub))
            text = "".join(sub)
            acc.append(text)
            ctx.links.append({"text": text, "url": url, "part": ctx.part})
            ctx.label("hyperlink", url)
            tip = ' w:tooltip="%s"' % xml_attr(it.tooltip) if it.tooltip else ""
            if it.tooltip:
                ctx.label("hyperlink_tooltip", it.tooltip)
            return '<w:hyperlink r:id="%s"%s w:history="1">%s</w:hyperlink>' % (rid, tip, "".join(inner))
        if isinstance(it, DocxComment):
            if ctx.where in ("header", "footer", "comment"):
                raise ValueError("页眉页脚 / 批注内不能再放批注")
            cid = ctx.next_ann()
            sub = []
            inner = "".join(self._inline(x, ctx, fmt, sub) for x in _items(it.content))
            anchor = "".join(sub)
            acc.append(anchor)
            author = it.author or self.author
            initials = it.initials if it.initials is not None else author[:1]
            ctx.comments.append({"id": cid, "author": author, "initials": initials,
                                 "date": _wdate(it.dt or self.dt), "text": _clean(it.text), "anchor": anchor})
            ctx.label("comment", _clean(it.text))
            return ('<w:commentRangeStart w:id="%d"/>%s<w:commentRangeEnd w:id="%d"/>'
                    '<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr>'
                    '<w:commentReference w:id="%d"/></w:r>' % (cid, inner, cid, cid))
        if isinstance(it, DocxImage):
            return self._image(it, ctx, fmt)
        if isinstance(it, DocxField):
            res = it.result or ""
            if res:
                acc.append(res)
            return '<w:fldSimple w:instr=" %s ">%s</w:fldSimple>' % (
                xml_attr(it.instr.strip()),
                "<w:r>%s%s</w:r>" % (_rpr_xml(fmt, ctx), _text_xml(res)) if res else "")
        raise TypeError("不支持的段内元素：%r" % (it,))

    def _run(self, r: DocxRun, ctx: _Ctx, fmt: dict, acc: list, deleted: bool = False) -> str:
        f = dict(fmt)
        f.update(r.fmt())
        text = _clean(r.text).replace("\r\n", "\n").replace("\r", "\n")
        acc.append(text)
        if f.get("hidden") and text and not deleted:
            ctx.hidden.append(text)
        return "<w:r>%s%s</w:r>" % (_rpr_xml(f, ctx), _text_xml(text, "w:delText" if deleted else "w:t"))

    def _image(self, img: DocxImage, ctx: _Ctx, fmt: dict) -> str:
        rid, media, ext = ctx.media_rid(img.data)
        wpx, hpx = _opc.image_size(img.data)
        wpx, hpx = max(1, int(wpx)), max(1, int(hpx))
        maxw = self.text_width_twips * EMU_PER_TWIP
        if img.width_cm and img.height_cm:
            cx, cy = int(img.width_cm * EMU_PER_CM), int(img.height_cm * EMU_PER_CM)
        elif img.width_cm:
            cx = int(img.width_cm * EMU_PER_CM)
            cy = int(cx * hpx / wpx)
        elif img.height_cm:
            cy = int(img.height_cm * EMU_PER_CM)
            cx = int(cy * wpx / hpx)
        else:
            cx, cy = wpx * 9525, hpx * 9525
            if cx > maxw:
                cy = int(cy * maxw / cx)
                cx = maxw
        ctx.docpr += 1
        pid = ctx.docpr
        name = img.name or "图片 %d" % pid
        descr = img.descr or ""
        ctx.label("image_alt", descr)
        ctx.images.append({"id": pid, "media": "word/" + media, "ext": ext, "px": (wpx, hpx),
                           "emu": (cx, cy), "name": name, "descr": descr, "part": ctx.part})
        fname = media.rsplit("/", 1)[1]
        rpr = _rpr_xml({k: v for k, v in fmt.items() if k == "hidden"}, ctx)
        return (
            '<w:r>%s<w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0">'
            '<wp:extent cx="%d" cy="%d"/><wp:effectExtent l="0" t="0" r="0" b="0"/>'
            '<wp:docPr id="%d" name="%s"%s/>'
            '<wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr>'
            '<a:graphic><a:graphicData uri="%s"><pic:pic>'
            '<pic:nvPicPr><pic:cNvPr id="%d" name="%s"/><pic:cNvPicPr/></pic:nvPicPr>'
            '<pic:blipFill><a:blip r:embed="%s"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>'
            '<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="%d" cy="%d"/></a:xfrm>'
            '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>'
            '</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>' % (
                rpr, cx, cy, pid, xml_attr(name), (' descr="%s"' % xml_attr(descr)) if descr else "",
                NS_PIC, pid, xml_attr(fname), rid, cx, cy))

    def _para(self, p: _Para, ctx: _Ctx) -> tuple:
        """返回 (xml, 段落文字)。段落文字不含被删除的文字。"""
        ppr = []
        if p.style:
            ppr.append('<w:pStyle w:val="%s"/>' % xml_attr(p.style))
        if p.keep_next:
            ppr.append("<w:keepNext/>")
        if p.page_break_before:
            ppr.append("<w:pageBreakBefore/>")
        if p.numpr:
            idx, level, numbered = p.numpr
            ppr.append('<w:numPr><w:ilvl w:val="%d"/><w:numId w:val="%d"/></w:numPr>'
                       % (level, ctx.num_for(idx, numbered)))
        if p.indent_first_chars:
            n = int(p.indent_first_chars)
            ppr.append('<w:ind w:firstLineChars="%d" w:firstLine="%d"/>'
                       % (n * 100, int(n * self.font_size * 20)))
        if p.align:
            ppr.append('<w:jc w:val="%s"/>' % p.align)
        mark = []
        items = p.items
        if p.revision:
            kind, author, dt = p.revision
            author = author or self.author
            mid = ctx.next_ann()
            mark.append('<w:%s w:id="%d" w:author="%s" w:date="%s"/>'
                        % (kind, mid, xml_attr(author), _wdate(dt or self.dt)))
            items = [DocxIns(items, author, dt) if kind == "ins" else DocxDel(items, author, dt)]
        if mark:
            ppr.append("<w:rPr>%s</w:rPr>" % "".join(mark))
        if p.comment:
            c = dict(p.comment)
            items = [DocxComment(items, c.get("text", ""), c.get("author"), c.get("initials"), c.get("dt"))]
        acc: list = []
        body = "".join(self._inline(it, ctx, p.fmt, acc) for it in items)
        ppr_xml = "<w:pPr>%s</w:pPr>" % "".join(ppr) if ppr else ""
        if not ppr_xml and not body:
            return "<w:p/>", ""
        return "<w:p>%s%s</w:p>" % (ppr_xml, body), "".join(acc)

    def _cell_paras(self, value, fmt: dict) -> list:
        if value is None:
            return []
        if isinstance(value, (int, float)) and not isinstance(value, bool):
            value = str(value)
        if isinstance(value, str):
            return [_Para([line] if line else [], fmt=dict(fmt)) for line in
                    value.replace("\r\n", "\n").split("\n")]
        return [_Para(_items(value), fmt=dict(fmt))]

    def _table(self, t: _Table, ctx: _Ctx) -> str:
        ncols = len(t.rows[0])
        widths = t.col_widths or [self.text_width_twips // ncols] * ncols
        owner = {}
        for i, (r0, c0, r1, c1) in enumerate(t.merges):
            for rr in range(r0, r1 + 1):
                for cc in range(c0, c1 + 1):
                    owner[(rr, cc)] = i
        out = ["<w:tbl><w:tblPr>"]
        out.append('<w:tblStyle w:val="%s"/>' % xml_attr(t.style))
        out.append('<w:tblW w:w="%d" w:type="dxa"/>' % sum(widths))
        if t.align:
            out.append('<w:jc w:val="%s"/>' % t.align)
        if t.borders:
            out.append("<w:tblBorders>%s</w:tblBorders>" % "".join(
                '<w:%s w:val="single" w:sz="4" w:space="0" w:color="auto"/>' % s
                for s in ("top", "left", "bottom", "right", "insideH", "insideV")))
        out.append('<w:tblLayout w:type="fixed"/>')
        out.append('<w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="1" '
                   'w:lastColumn="0" w:noHBand="0" w:noVBand="1"/>')
        out.append("</w:tblPr><w:tblGrid>")
        out.extend('<w:gridCol w:w="%d"/>' % w for w in widths)
        out.append("</w:tblGrid>")
        for r, row in enumerate(t.rows):
            is_head = t.header and r == 0
            out.append("<w:tr>")
            if is_head:
                out.append("<w:trPr><w:tblHeader/></w:trPr>")
            c = 0
            while c < ncols:
                span, vm, value = 1, None, row[c]
                if (r, c) in owner:
                    r0, c0, r1, c1 = t.merges[owner[(r, c)]]
                    span = c1 - c0 + 1
                    if r1 > r0:
                        vm = "restart" if r == r0 else "continue"
                    value = t.rows[r0][c0] if r == r0 else None
                tcpr = ['<w:tcW w:w="%d" w:type="dxa"/>' % sum(widths[c:c + span])]
                if span > 1:
                    tcpr.append('<w:gridSpan w:val="%d"/>' % span)
                if vm == "restart":
                    tcpr.append('<w:vMerge w:val="restart"/>')
                elif vm == "continue":
                    tcpr.append("<w:vMerge/>")
                if is_head:
                    tcpr.append('<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>')
                tcpr.append('<w:vAlign w:val="center"/>')
                out.append("<w:tc><w:tcPr>%s</w:tcPr>" % "".join(tcpr))
                paras = self._cell_paras(value, {"bold": True} if is_head else {})
                texts = []
                if not paras:
                    out.append("<w:p/>")
                for p in paras:
                    x, txt = self._para(p, ctx)
                    out.append(x)
                    texts.append(txt)
                ctx.label("table", "\n".join(texts).strip("\n"))
                out.append("</w:tc>")
                c += span
            out.append("</w:tr>")
        out.append("</w:tbl>")
        return "".join(out)

    def _hf_part(self, kind_tag: str, content, page_number: bool, ctx: _Ctx, index: int,
                 extra_marker: bool) -> tuple:
        """渲染页眉 / 页脚部件，返回 (部件名, 文字列表)。"""
        part = "word/%s%d.xml" % ("header" if kind_tag == "hdr" else "footer", index)
        ctx.part = part
        ctx.rels = self._pkg.rels_for(part)
        ctx.where = "header" if kind_tag == "hdr" else "footer"
        style = "Header" if kind_tag == "hdr" else "Footer"
        if isinstance(content, str):
            paras = [_Para([line] if line else [], style=style) for line in
                     content.replace("\r\n", "\n").split("\n")]
        else:
            its = _items(content)
            paras = [_Para(its, style=style)] if its else []
        if page_number:
            if not paras:
                paras.append(_Para([], style=style))
            paras[-1].items = list(paras[-1].items) + [" 第 ", DocxField("PAGE", "1"), " 页"]
        if extra_marker:
            paras.append(_Para([TEST_MARKER_LINE], style=style))
        if not paras:
            paras.append(_Para([], style=style))
        xmls, texts = [], []
        for p in paras:
            x, t = self._para(p, ctx)
            xmls.append(x)
            texts.append(t)
        xml = '%s<w:%s %s>%s</w:%s>' % (XML_DECL, kind_tag, _ROOT_NS, "".join(xmls), kind_tag)
        self._pkg.add_part(part, xml, CT_HEADER if kind_tag == "hdr" else CT_FOOTER)
        for t in texts:
            ctx.label(ctx.where, t)
        return part, texts

    def build(self, macro: bool = False, *, path=None, ensure_marker: bool = True,
              vba_module_code: Optional[str] = None) -> Artifact:
        """生成文档。

        macro            False 输出 docx；True 输出 docm（主部件内容类型
                         application/vnd.ms-word.document.macroEnabled.main+xml，并带 word/vbaProject.bin）
        path             给出时同时写盘
        ensure_marker    True（默认）时，若正文 / 页眉 / 页脚里都没有 TEST_MARKER，
                         自动在默认页脚追加一段 TEST_MARKER_LINE
        vba_module_code  传给 _opc.vba_project_bin 的 VBA 模块源码（fmtkit.vba 可用时生效）

        返回 Artifact：
          data   docx/docm 字节；ext "docx" / "docm"
          texts  文件里可抽取的文字：正文各段（含插入与隐藏文字，不含删除文字）、表格各单元格、
                 页眉页脚、批注正文、被删除文字、超链接 URL、图片替代文字、远程模板 URL、属性值
          meta   labeled_texts [(类别, 文字)]、comments、revisions、deleted_texts、inserted_texts、
                 hidden_texts、hyperlinks、images、attached_template、properties、custom_properties、
                 parts（全部部件名）、macro、vba_is_real
        """
        pkg = _opc.Package(self.dt)
        self._pkg = pkg
        ctx = _Ctx(self, pkg)
        ctx.use_font(self.latin_font)
        ctx.use_font(self.east_asia_font)
        ctx.use_font(self.heading_east_asia_font)
        doc_part = "word/document.xml"
        pkg.root_rels.add(_opc.RT_OFFICE_DOC, doc_part)
        drels = pkg.rels_for(doc_part)
        pkg.add_part(doc_part, b"", CT_DOCM_MAIN if macro else CT_DOCX_MAIN)  # 占位，保证部件顺序
        drels.add(_opc.RT_STYLES, "styles.xml")
        drels.add(RT_SETTINGS, "settings.xml")
        drels.add(RT_WEBSETTINGS, "webSettings.xml")
        drels.add(RT_FONTTABLE, "fontTable.xml")

        # ---- 正文 ----
        ctx.part, ctx.rels, ctx.where = doc_part, drels, "body"
        body = []
        blocks = list(self.blocks)
        prev = None
        for blk in blocks:
            if isinstance(blk, _Table) and isinstance(prev, _Table):
                body.append("<w:p/>")  # 相邻表格之间必须隔一段，否则 Word 会把它们并成一张表
            if isinstance(blk, _Para):
                x, t = self._para(blk, ctx)
                body.append(x)
                ctx.label("body", t)
            elif isinstance(blk, _Table):
                body.append(self._table(blk, ctx))
            elif isinstance(blk, _PageBreak):
                body.append('<w:p><w:r><w:br w:type="page"/></w:r></w:p>')
            prev = blk
        if isinstance(prev, _Table) or not body:
            body.append("<w:p/>")

        # ---- 页眉页脚 ----
        has_marker = any(TEST_MARKER in t for _, t in ctx.labeled if _ in ("body", "table"))
        sect_refs = []
        hdr_texts, ftr_texts = {}, {}
        for i, (kind, content) in enumerate(self.headers.items(), 1):
            part, texts = self._hf_part("hdr", content, False, ctx, i, False)
            hdr_texts[kind] = texts
            rid = drels.add(RT_HEADER, part.split("/", 1)[1])
            sect_refs.append('<w:headerReference w:type="%s" r:id="%s"/>' % (kind, rid))
            has_marker = has_marker or any(TEST_MARKER in t for t in texts)
        footers = dict(self.footers)
        if ensure_marker and not has_marker and not any(TEST_MARKER in t for t in self._footer_plain()):
            content, pn = footers.get("default", ([], False))
            footers["default"] = (content, pn, True)
        for i, (kind, val) in enumerate(footers.items(), 1):
            content, pn = val[0], val[1]
            add_marker = len(val) > 2
            part, texts = self._hf_part("ftr", content, pn, ctx, i, add_marker)
            ftr_texts[kind] = texts
            rid = drels.add(RT_FOOTER, part.split("/", 1)[1])
            sect_refs.append('<w:footerReference w:type="%s" r:id="%s"/>' % (kind, rid))
        ctx.part, ctx.rels, ctx.where = doc_part, drels, "body"

        w, h = (PAGE_H, PAGE_W) if self.landscape else (PAGE_W, PAGE_H)
        sect = ['<w:sectPr>', "".join(sect_refs),
                '<w:pgSz w:w="%d" w:h="%d"%s/>' % (w, h, ' w:orient="landscape"' if self.landscape else ""),
                '<w:pgMar w:top="%d" w:right="%d" w:bottom="%d" w:left="%d" w:header="851" w:footer="992" '
                'w:gutter="0"/>' % (MARGIN_TB, MARGIN_LR, MARGIN_TB, MARGIN_LR),
                '<w:cols w:space="425"/>']
        if "first" in self.headers or "first" in footers:
            sect.append("<w:titlePg/>")
        sect.append('<w:docGrid w:type="lines" w:linePitch="312"/></w:sectPr>')
        doc_xml = '%s<w:document %s><w:body>%s%s</w:body></w:document>' % (
            XML_DECL, _ROOT_NS, "".join(body), "".join(sect))
        pkg.add_part(doc_part, doc_xml)

        # ---- 批注 ----
        if ctx.comments:
            pkg.add_part("word/comments.xml", self._comments_xml(ctx), CT_COMMENTS)
            drels.add(_opc.RT_COMMENTS, "comments.xml")
        # ---- 编号 ----
        if ctx.nums:
            pkg.add_part("word/numbering.xml", self._numbering_xml(ctx), CT_NUMBERING)
            drels.add(RT_NUMBERING, "numbering.xml")
        # ---- 固定部件 ----
        even = "even" in self.headers or "even" in footers
        pkg.add_part("word/styles.xml", self._styles_xml(ctx), CT_STYLES)
        tpl_rid = None
        if self.template_url:
            tpl_rid = pkg.rels_for("word/settings.xml").add(RT_ATTACHED_TEMPLATE, self.template_url,
                                                            external=True)
            ctx.label("attached_template", self.template_url)
        pkg.add_part("word/settings.xml", self._settings_xml(even, tpl_rid), CT_SETTINGS)
        pkg.add_part("word/webSettings.xml", self._websettings_xml(), CT_WEBSETTINGS)
        pkg.add_part("word/fontTable.xml", self._fonttable_xml(ctx), CT_FONTTABLE)
        # ---- 宏 ----
        vba_real = None
        if macro:
            vba, vba_real = _opc.vba_project_bin("word", vba_module_code)
            pkg.add_part("word/vbaProject.bin", vba)
            if vba_real:
                try:
                    from .. import vba as _vba
                    for m in _vba.read_vba_project(vba).get("modules", []):
                        ctx.label("vba_source", m.get("source", ""))
                except Exception:  # pragma: no cover - 读取失败不影响生成
                    pass
            pkg.ct.default("bin", _opc.CT_VBA)
            drels.add(_opc.RT_VBA, "vbaProject.bin")
        # ---- 属性 ----
        props = self._resolved_props()
        visible = "".join(t for k, t in ctx.labeled if k in ("body", "table"))
        n_paras = sum(1 for k, t in ctx.labeled if k == "body")
        pkg.add_core_app(
            _opc.core_xml(title=props["title"], subject=props["subject"], creator=props["author"],
                          keywords=props["keywords"], description=props["description"],
                          last_modified_by=props["last_modified_by"], revision=props["revision"],
                          created=props["created"], modified=props["modified"], category=props["category"],
                          content_status=props["content_status"]),
            _opc.app_xml(application="Microsoft Office Word", company=props["company"],
                         manager=props["manager"], extra_xml=self._app_stats(visible, props, n_paras)))
        for k in ("title", "subject", "author", "keywords", "description", "last_modified_by", "category",
                  "content_status", "company", "manager"):
            ctx.label("property:" + k, _clean(props[k]) if props[k] else "")
        if self.custom_props:
            pkg.add_part("docProps/custom.xml", self._custom_xml(), CT_CUSTOM)
            pkg.root_rels.add(_opc.RT_CUSTOM, "docProps/custom.xml")
            for k, v in self.custom_props.items():
                ctx.label("custom_property", _clean(k))
                ctx.label("custom_property", _clean(self._custom_value_text(v)))

        data = pkg.to_bytes()
        self._pkg = None
        parts = ["[Content_Types].xml", "_rels/.rels"] + list(pkg.parts) + [
            (p.rpartition("/")[0] + "/_rels/" + p.rpartition("/")[2] + ".rels").lstrip("/")
            for p, r in pkg.part_rels.items() if len(r)]
        meta = {
            "format": "docm" if macro else "docx",
            "labeled_texts": list(ctx.labeled),
            "comments": ctx.comments,
            "revisions": ctx.revisions,
            "deleted_texts": [r["text"] for r in ctx.revisions if r["type"] == "del" and r["text"]],
            "inserted_texts": [r["text"] for r in ctx.revisions if r["type"] == "ins" and r["text"]],
            "hidden_texts": list(ctx.hidden),
            "hyperlinks": ctx.links,
            "images": ctx.images,
            "headers": hdr_texts,
            "footers": ftr_texts,
            "attached_template": self.template_url,
            "properties": {k: (w3cdtf(v) if isinstance(v, _dt.datetime) else v) for k, v in props.items()},
            "custom_properties": {str(k): self._custom_value_text(v) for k, v in self.custom_props.items()},
            "parts": parts,
            "macro": macro,
        }
        if macro:
            meta["vba_is_real"] = vba_real
        art = Artifact(data=data, texts=[t for _, t in ctx.labeled], ext="docm" if macro else "docx",
                       meta=meta)
        save(art, path)
        return art

    def _footer_plain(self) -> list:
        out = []
        for content, _pn in self.footers.values():
            for it in _items(content):
                if isinstance(it, str):
                    out.append(it)
                elif isinstance(it, DocxRun):
                    out.append(it.text)
        return out

    # ---- 属性 ----
    def _resolved_props(self) -> dict:
        p = dict(title="", subject="", author=self.author, keywords="", description="", last_modified_by="",
                 category="", content_status="", company="", manager="", revision=1, created=self.dt,
                 modified=None, template=None, total_time=0)
        p.update(self.props)
        if not p["last_modified_by"]:
            p["last_modified_by"] = p["author"]
        if p["modified"] is None:
            p["modified"] = p["created"]
        if p["template"] is None:
            p["template"] = (self.template_url.replace("\\", "/").rsplit("/", 1)[-1]
                             if self.template_url else "Normal.dotm")
        return p

    @staticmethod
    def _app_stats(visible: str, props: dict, n_paras: int) -> str:
        no_ws = re.sub(r"\s", "", visible)
        cjk = len(re.findall(r"[㐀-鿿豈-﫿]", visible))
        latin_words = len(re.findall(r"[A-Za-z0-9_.@:/\\-]+", visible))
        words = cjk + latin_words
        chars = len(no_ws)
        return ("<Template>%s</Template><TotalTime>%d</TotalTime><Pages>1</Pages><Words>%d</Words>"
                "<Characters>%d</Characters><Lines>%d</Lines><Paragraphs>%d</Paragraphs>"
                "<CharactersWithSpaces>%d</CharactersWithSpaces>" % (
                    xml_escape(props["template"]), int(props["total_time"] or 0), words, chars,
                    max(1, chars // 40), max(1, n_paras), len(visible)))

    @staticmethod
    def _custom_value_text(v) -> str:
        if isinstance(v, _dt.datetime):
            return w3cdtf(v)
        if isinstance(v, bool):
            return "true" if v else "false"
        return str(v)

    def _custom_xml(self) -> str:
        out = [XML_DECL, '<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/'
               'custom-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/'
               'docPropsVTypes">']
        for pid, (k, v) in enumerate(self.custom_props.items(), 2):
            if isinstance(v, bool):
                val = "<vt:bool>%s</vt:bool>" % ("true" if v else "false")
            elif isinstance(v, int):
                val = "<vt:i4>%d</vt:i4>" % v
            elif isinstance(v, float):
                val = "<vt:r8>%r</vt:r8>" % v
            elif isinstance(v, _dt.datetime):
                val = "<vt:filetime>%s</vt:filetime>" % w3cdtf(v)
            else:
                val = "<vt:lpwstr>%s</vt:lpwstr>" % xml_escape(str(v))
            out.append('<property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="%d" name="%s">%s'
                       '</property>' % (pid, xml_attr(str(k)), val))
        out.append("</Properties>")
        return "".join(out)

    # ---- 固定部件 ----
    def _comments_xml(self, ctx: _Ctx) -> str:
        out = [XML_DECL, '<w:comments %s>' % _ROOT_NS]
        old = ctx.where
        ctx.where = "comment"
        for c in ctx.comments:
            out.append('<w:comment w:id="%d" w:author="%s" w:date="%s" w:initials="%s">' % (
                c["id"], xml_attr(c["author"]), c["date"], xml_attr(c["initials"])))
            for i, line in enumerate(c["text"].replace("\r\n", "\n").split("\n")):
                ref = ('<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:annotationRef/></w:r>'
                       if i == 0 else "")
                out.append('<w:p><w:pPr><w:pStyle w:val="CommentText"/></w:pPr>%s%s</w:p>' % (
                    ref, "<w:r>%s</w:r>" % _text_xml(line) if line else ""))
            out.append("</w:comment>")
        ctx.where = old
        out.append("</w:comments>")
        return "".join(out)

    @staticmethod
    def _numbering_xml(ctx: _Ctx) -> str:
        out = [XML_DECL, '<w:numbering %s>' % _ROOT_NS]
        bullets = ("•", "◦", "▪")
        numfmts = (("decimal", "%1."), ("lowerLetter", "%2)"), ("lowerRoman", "%3."))
        for aid in (0, 1):
            out.append('<w:abstractNum w:abstractNumId="%d"><w:nsid w:val="%08X"/>'
                       '<w:multiLevelType w:val="hybridMultilevel"/>' % (aid, 0x46540000 + aid))
            for lvl in range(9):
                ind = 420 * (lvl + 1)
                if aid == 0:
                    fmt, text = "bullet", bullets[lvl % 3]
                else:
                    fmt, text = numfmts[lvl % 3]
                    text = text.replace(text[1], str(lvl + 1))
                out.append('<w:lvl w:ilvl="%d"><w:start w:val="1"/><w:numFmt w:val="%s"/>'
                           '<w:lvlText w:val="%s"/><w:lvlJc w:val="left"/>'
                           '<w:pPr><w:ind w:left="%d" w:hanging="420"/></w:pPr>%s</w:lvl>' % (
                               lvl, fmt, xml_attr(text), ind,
                               '<w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/></w:rPr>' if aid == 0 else ""))
            out.append("</w:abstractNum>")
        for nid, aid, restart in ctx.nums:
            out.append('<w:num w:numId="%d"><w:abstractNumId w:val="%d"/>%s</w:num>' % (
                nid, aid, '<w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride>'
                if restart else ""))
        out.append("</w:numbering>")
        return "".join(out)

    def _styles_xml(self, ctx: _Ctx) -> str:
        lf, ef, hf = (xml_attr(self.latin_font), xml_attr(self.east_asia_font),
                      xml_attr(self.heading_east_asia_font))
        sz = int(round(self.font_size * 2))
        s = [XML_DECL, '<w:styles %s>' % _ROOT_NS,
             '<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="%s" w:eastAsia="%s" w:hAnsi="%s" '
             'w:cs="%s"/><w:kern w:val="2"/><w:sz w:val="%d"/><w:szCs w:val="%d"/>'
             '<w:lang w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-SA"/></w:rPr></w:rPrDefault>'
             '<w:pPrDefault><w:pPr><w:spacing w:after="60" w:line="300" w:lineRule="auto"/></w:pPr>'
             '</w:pPrDefault></w:docDefaults>' % (lf, ef, lf, lf, sz, sz)]

        def pst(sid, name, ppr="", rpr="", based="Normal", nxt="Normal", extra=""):
            s.append('<w:style w:type="paragraph" w:styleId="%s"><w:name w:val="%s"/>%s%s%s'
                     '<w:qFormat/>%s%s</w:style>' % (
                         sid, name, '<w:basedOn w:val="%s"/>' % based if based else "",
                         '<w:next w:val="%s"/>' % nxt if nxt else "", extra,
                         "<w:pPr>%s</w:pPr>" % ppr if ppr else "", "<w:rPr>%s</w:rPr>" % rpr if rpr else ""))

        s.append('<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>'
                 '<w:qFormat/><w:pPr><w:widowControl w:val="0"/><w:jc w:val="both"/></w:pPr></w:style>')
        s.append('<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont">'
                 '<w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/>'
                 '<w:unhideWhenUsed/></w:style>')
        s.append('<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/>'
                 '<w:uiPriority w:val="99"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w="0" '
                 'w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/>'
                 '<w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr>'
                 '</w:style>')
        s.append('<w:style w:type="numbering" w:default="1" w:styleId="NoList"><w:name w:val="No List"/>'
                 '<w:uiPriority w:val="99"/><w:semiHidden/><w:unhideWhenUsed/></w:style>')
        hfonts = '<w:rFonts w:eastAsia="%s"/>' % hf
        pst("Title", "Title", '<w:spacing w:before="240" w:after="60"/><w:jc w:val="center"/>'
            '<w:outlineLvl w:val="0"/>', hfonts + '<w:b/><w:bCs/><w:kern w:val="28"/><w:sz w:val="36"/>'
            '<w:szCs w:val="36"/>', extra='<w:uiPriority w:val="10"/>')
        pst("Subtitle", "Subtitle", '<w:spacing w:before="60" w:after="120"/><w:jc w:val="center"/>'
            '<w:outlineLvl w:val="1"/>', hfonts + '<w:kern w:val="28"/><w:sz w:val="28"/><w:szCs w:val="28"/>',
            extra='<w:uiPriority w:val="11"/>')
        for lvl in range(1, 7):
            hs = _HEADING_SZ[lvl]
            pst("Heading%d" % lvl, "heading %d" % lvl,
                '<w:keepNext/><w:keepLines/><w:spacing w:before="%d" w:after="%d"/><w:outlineLvl w:val="%d"/>'
                % (340 if lvl == 1 else 260, 330 if lvl == 1 else 260, lvl - 1),
                hfonts + '<w:b/><w:bCs/>%s<w:sz w:val="%d"/><w:szCs w:val="%d"/>' % (
                    '<w:kern w:val="44"/>' if lvl == 1 else "", hs, hs),
                extra='<w:uiPriority w:val="9"/>' + ("" if lvl == 1 else "<w:unhideWhenUsed/>"))
        pst("ListParagraph", "List Paragraph", '<w:ind w:firstLineChars="0" w:firstLine="0"/>',
            extra='<w:uiPriority w:val="34"/>')
        pst("Caption", "caption", '<w:jc w:val="center"/>', '<w:sz w:val="18"/><w:szCs w:val="18"/>',
            extra='<w:uiPriority w:val="35"/><w:unhideWhenUsed/>')
        pst("Quote", "Quote", '<w:ind w:left="864" w:right="864"/>', '<w:i/><w:iCs/><w:color w:val="404040"/>',
            extra='<w:uiPriority w:val="29"/>')
        pst("CommentText", "annotation text", '<w:jc w:val="left"/>', "", nxt="",
            extra='<w:uiPriority w:val="99"/><w:unhideWhenUsed/>')
        pst("Header", "header", '<w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/>'
            '</w:pBdr><w:tabs><w:tab w:val="center" w:pos="4153"/><w:tab w:val="right" w:pos="8306"/>'
            '</w:tabs><w:snapToGrid w:val="0"/><w:jc w:val="center"/>', '<w:sz w:val="18"/><w:szCs w:val="18"/>',
            extra='<w:uiPriority w:val="99"/><w:unhideWhenUsed/>')
        pst("Footer", "footer", '<w:tabs><w:tab w:val="center" w:pos="4153"/><w:tab w:val="right" '
            'w:pos="8306"/></w:tabs><w:snapToGrid w:val="0"/><w:jc w:val="left"/>',
            '<w:sz w:val="18"/><w:szCs w:val="18"/>', extra='<w:uiPriority w:val="99"/><w:unhideWhenUsed/>')
        s.append('<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/>'
                 '<w:basedOn w:val="DefaultParagraphFont"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/>'
                 '<w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>')
        s.append('<w:style w:type="character" w:styleId="CommentReference"><w:name w:val="annotation reference"/>'
                 '<w:basedOn w:val="DefaultParagraphFont"/><w:uiPriority w:val="99"/><w:semiHidden/>'
                 '<w:unhideWhenUsed/><w:rPr><w:sz w:val="21"/><w:szCs w:val="21"/></w:rPr></w:style>')
        s.append('<w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/>'
                 '<w:basedOn w:val="DefaultParagraphFont"/><w:uiPriority w:val="22"/><w:qFormat/>'
                 '<w:rPr><w:b/><w:bCs/></w:rPr></w:style>')
        s.append('<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/>'
                 '<w:basedOn w:val="TableNormal"/><w:uiPriority w:val="39"/><w:pPr><w:spacing w:after="0" '
                 'w:line="240" w:lineRule="auto"/></w:pPr><w:tblPr><w:tblBorders>%s</w:tblBorders></w:tblPr>'
                 '</w:style>' % "".join('<w:%s w:val="single" w:sz="4" w:space="0" w:color="auto"/>' % b
                                        for b in ("top", "left", "bottom", "right", "insideH", "insideV")))
        s.append("</w:styles>")
        return "".join(s)

    def _settings_xml(self, even: bool, tpl_rid: Optional[str]) -> str:
        s = [XML_DECL, '<w:settings %s>' % _ROOT_NS, '<w:zoom w:percent="100"/>']
        if tpl_rid:
            s.append('<w:attachedTemplate r:id="%s"/>' % tpl_rid)
        if self.track_revisions:
            s.append("<w:trackRevisions/>")
        s.append('<w:defaultTabStop w:val="420"/>')
        if even:
            s.append("<w:evenAndOddHeaders/>")
        s.append('<w:drawingGridVerticalSpacing w:val="156"/>'
                 '<w:displayHorizontalDrawingGridEvery w:val="0"/>'
                 '<w:displayVerticalDrawingGridEvery w:val="2"/>'
                 '<w:characterSpacingControl w:val="compressPunctuation"/>'
                 '<w:compat>'
                 '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" '
                 'w:val="15"/>'
                 '<w:compatSetting w:name="overrideTableStyleFontSizeAndJustification" '
                 'w:uri="http://schemas.microsoft.com/office/word" w:val="1"/>'
                 '<w:compatSetting w:name="enableOpenTypeFeatures" w:uri="http://schemas.microsoft.com/office/word" '
                 'w:val="1"/>'
                 '<w:compatSetting w:name="doNotFlipMirrorIndents" w:uri="http://schemas.microsoft.com/office/word" '
                 'w:val="1"/>'
                 '</w:compat>'
                 '<w:themeFontLang w:val="en-US" w:eastAsia="zh-CN"/>'
                 '<w:decimalSymbol w:val="."/><w:listSeparator w:val=","/>'
                 '</w:settings>')
        return "".join(s)

    @staticmethod
    def _websettings_xml() -> str:
        return ('%s<w:webSettings xmlns:w="%s"><w:optimizeForBrowser/><w:allowPNG/></w:webSettings>'
                % (XML_DECL, NS_W))

    @staticmethod
    def _fonttable_xml(ctx: _Ctx) -> str:
        out = [XML_DECL, '<w:fonts xmlns:w="%s">' % NS_W]
        for name in ctx.fonts:
            info = _FONT_INFO.get(name)
            if info:
                alt, panose, charset, family, pitch = info
                out.append('<w:font w:name="%s">%s<w:panose1 w:val="%s"/><w:charset w:val="%s"/>'
                           '<w:family w:val="%s"/><w:pitch w:val="%s"/></w:font>' % (
                               xml_attr(name), '<w:altName w:val="%s"/>' % xml_attr(alt) if alt else "",
                               panose, charset, family, pitch))
            else:
                out.append('<w:font w:name="%s"><w:family w:val="auto"/><w:pitch w:val="variable"/></w:font>'
                           % xml_attr(name))
        out.append("</w:fonts>")
        return "".join(out)


# ---------------------------------------------------------------------------
# 便捷函数
# ---------------------------------------------------------------------------
def make_docx(*, blocks: Sequence[Any] = (), header: Any = None, footer: Any = None,
              footer_page_number: bool = False, title: Optional[str] = None, author: Optional[str] = None,
              last_modified_by: Optional[str] = None, company: Optional[str] = None,
              subject: Optional[str] = None, keywords: Optional[str] = None,
              description: Optional[str] = None, manager: Optional[str] = None,
              category: Optional[str] = None, custom_properties: Optional[dict] = None,
              created: Optional[_dt.datetime] = None, modified: Optional[_dt.datetime] = None,
              attached_template: Optional[str] = None, macro: bool = False, dt: Optional[_dt.datetime] = None,
              path=None, ensure_marker: bool = True, **builder_kw) -> Artifact:
    """一次调用生成 docx / docm。

    blocks  块列表，每项可以是：
              str                                   普通段落
              DocxRun / 段内元素列表                 一个段落
              {"heading": 内容, "level": 1}          标题（level 0 = Title）
              {"p": 内容, ...paragraph() 的关键字}    段落（如 style、bold、hidden、comment）
              {"table": rows, "merges": [...], "header": True, "col_widths_cm": [...]}
              {"image": bytes, "width_cm": 8, "descr": "…", "caption": "…"}
              {"bullets": [...]} / {"numbered": [...]}
              {"link": 文字, "url": 地址}            超链接段落
              {"ins": 内容, "author": …} / {"del": 内容, "author": …}  整段修订
              {"page_break": True}
    header / footer      页眉 / 页脚内容；footer_page_number=True 时页脚带页码
    title … category     文档属性（见 DocxBuilder.properties）
    custom_properties    自定义属性 dict
    created / modified   属性时间，默认 dt
    attached_template    远程模板 URL（settings.xml w:attachedTemplate）
    macro                True 生成 docm
    dt                   默认时间（DEFAULT_DT）
    path                 给出时写盘
    ensure_marker        同 DocxBuilder.build
    builder_kw           其余传给 DocxBuilder（east_asia_font、landscape、track_revisions 等）
    返回 Artifact（见 DocxBuilder.build）。
    """
    b = DocxBuilder(dt=dt, author=author or "示例用户", **builder_kw)
    for blk in blocks:
        if isinstance(blk, dict):
            d = dict(blk)
            if "heading" in d:
                b.heading(d.pop("heading"), d.pop("level", 1), **d)
            elif "p" in d:
                b.paragraph(d.pop("p"), **d)
            elif "table" in d:
                b.table(d.pop("table"), **d)
            elif "image" in d:
                b.image(d.pop("image"), **d)
            elif "bullets" in d:
                b.bullets(d.pop("bullets"))
            elif "numbered" in d:
                b.numbered(d.pop("numbered"))
            elif "link" in d:
                b.hyperlink(d.pop("link"), d.pop("url"), **d)
            elif "ins" in d:
                b.insertion(d.pop("ins"), **d)
            elif "del" in d:
                b.deletion(d.pop("del"), **d)
            elif d.get("page_break"):
                b.page_break()
            else:
                raise ValueError("无法识别的块：%r" % (blk,))
        else:
            b.paragraph(blk)
    if header is not None:
        b.header(header)
    if footer is not None:
        b.footer(footer, page_number=footer_page_number)
    b.properties(title=title, author=author, last_modified_by=last_modified_by, company=company,
                 subject=subject, keywords=keywords, description=description, manager=manager,
                 category=category, created=created, modified=modified, custom=custom_properties)
    if attached_template:
        b.attached_template(attached_template)
    return b.build(macro=macro, path=path, ensure_marker=ensure_marker)
