"""OpenDocument（ODF 1.2 / 1.3）写入器：odt（文字）、ods（表格）、odp（演示）。

包结构（OASIS ODF 1.2 Part 3 “Packages”）：
  mimetype               第一个条目，STORED（不压缩）、无 extra field，内容为 media type（无换行）
  content.xml            正文
  styles.xml             样式、母版页（页眉页脚）
  meta.xml               文档属性：meta:generator、dc:title、dc:description、dc:subject、meta:keyword、
                         meta:initial-creator、dc:creator、meta:creation-date、dc:date、
                         meta:editing-cycles、meta:user-defined
  settings.xml           视图设置（ods 用 ActiveTable 指定打开时的活动工作表）
  META-INF/manifest.xml  列出包内全部部件及 media-type（不列 mimetype 与自身）

所有时间来自参数（默认 fmtkit.common.DEFAULT_DT），zip 条目时间固定，同样输入两次输出字节一致。
"""
from __future__ import annotations

import datetime as _dt
from typing import Any, Iterable, Optional, Sequence

from .common import (Artifact, DEFAULT_DT, TEST_MARKER, TEST_MARKER_LINE, ZipBuilder, iso_local, save,
                     xml_attr, xml_escape)

__all__ = ["make_odt", "make_ods", "make_odp", "MIME_ODT", "MIME_ODS", "MIME_ODP", "DEFAULT_GENERATOR"]

MIME_ODT = "application/vnd.oasis.opendocument.text"
MIME_ODS = "application/vnd.oasis.opendocument.spreadsheet"
MIME_ODP = "application/vnd.oasis.opendocument.presentation"

DEFAULT_GENERATOR = "fmtkit/0.1.0"

_XML_DECL = '<?xml version="1.0" encoding="UTF-8"?>\n'

_NS = {
    "office": "urn:oasis:names:tc:opendocument:xmlns:office:1.0",
    "style": "urn:oasis:names:tc:opendocument:xmlns:style:1.0",
    "text": "urn:oasis:names:tc:opendocument:xmlns:text:1.0",
    "table": "urn:oasis:names:tc:opendocument:xmlns:table:1.0",
    "draw": "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0",
    "fo": "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0",
    "xlink": "http://www.w3.org/1999/xlink",
    "dc": "http://purl.org/dc/elements/1.1/",
    "meta": "urn:oasis:names:tc:opendocument:xmlns:meta:1.0",
    "number": "urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0",
    "presentation": "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0",
    "svg": "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0",
    "smil": "urn:oasis:names:tc:opendocument:xmlns:smil-compatible:1.0",
    "anim": "urn:oasis:names:tc:opendocument:xmlns:animation:1.0",
    "config": "urn:oasis:names:tc:opendocument:xmlns:config:1.0",
    "of": "urn:oasis:names:tc:opendocument:xmlns:of:1.2",
    "ooo": "http://openoffice.org/2004/office",
}
_NS_ATTRS = " ".join('xmlns:%s="%s"' % kv for kv in _NS.items())
_NS_MANIFEST = "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"

_FONT_DECLS = ('<office:font-face-decls>'
               '<style:font-face style:name="宋体" svg:font-family="宋体" style:font-family-generic="system" '
               'style:font-pitch="variable"/>'
               '<style:font-face style:name="Liberation Sans" svg:font-family="&apos;Liberation Sans&apos;" '
               'style:font-family-generic="swiss" style:font-pitch="variable"/>'
               '</office:font-face-decls>')

_TEXT_PROPS_CJK = ('style:font-name="Liberation Sans" style:font-name-asian="宋体" style:font-name-complex="宋体" '
                   'fo:language="en" fo:country="US" style:language-asian="zh" style:country-asian="CN"')


# ---------------------------------------------------------------------------
# 公共辅助
# ---------------------------------------------------------------------------

class _Texts(list):
    def add(self, s: Any) -> None:
        if s is None:
            return
        s = str(s)
        if s.strip() and s not in self:
            self.append(s)


def _odf_inline(s: str) -> str:
    """把纯文本转成 ODF 行内标记：连续空格用 text:s，\\t 用 text:tab，\\n 用 text:line-break。"""
    out = []
    s = str(s)
    i = 0
    n = len(s)
    prev_space = True  # 段首空格也必须用 text:s
    while i < n:
        ch = s[i]
        if ch == " ":
            j = i
            while j < n and s[j] == " ":
                j += 1
            cnt = j - i
            if prev_space:
                out.append('<text:s text:c="%d"/>' % cnt if cnt > 1 else "<text:s/>")
            else:
                out.append(" ")
                if cnt > 1:
                    out.append('<text:s text:c="%d"/>' % (cnt - 1) if cnt > 2 else "<text:s/>")
            prev_space = True
            i = j
            continue
        if ch == "\t":
            out.append("<text:tab/>")
            prev_space = True
        elif ch == "\n":
            out.append("<text:line-break/>")
            prev_space = True
        elif ch == "\r":
            pass
        else:
            out.append(xml_escape(ch))
            prev_space = False
        i += 1
    return "".join(out)


def _odf_date(dt: Optional[_dt.datetime]) -> str:
    return iso_local(dt or DEFAULT_DT)


def _meta_xml(version: str, title: str, subject: str, description: str, keywords: Sequence[str],
              author: str, initial_creator: Optional[str], generator: str, created, modified,
              editing_cycles: int, user_defined: Optional[dict], language: str, texts: _Texts,
              stats: str = "") -> str:
    e = xml_escape
    p = [_XML_DECL, '<office:document-meta %s office:version="%s">' % (_NS_ATTRS, version), "<office:meta>"]
    p.append("<meta:generator>%s</meta:generator>" % e(generator))
    if title:
        p.append("<dc:title>%s</dc:title>" % e(title))
        texts.add(title)
    if description:
        p.append("<dc:description>%s</dc:description>" % e(description))
        texts.add(description)
    if subject:
        p.append("<dc:subject>%s</dc:subject>" % e(subject))
        texts.add(subject)
    for k in keywords:
        p.append("<meta:keyword>%s</meta:keyword>" % e(k))
        texts.add(k)
    ic = author if initial_creator is None else initial_creator
    if ic:
        p.append("<meta:initial-creator>%s</meta:initial-creator>" % e(ic))
        texts.add(ic)
    if author:
        p.append("<dc:creator>%s</dc:creator>" % e(author))
        texts.add(author)
    p.append("<meta:creation-date>%s</meta:creation-date>" % _odf_date(created))
    p.append("<dc:date>%s</dc:date>" % _odf_date(modified or created))
    if language:
        p.append("<dc:language>%s</dc:language>" % e(language))
    p.append("<meta:editing-cycles>%d</meta:editing-cycles>" % int(editing_cycles))
    if stats:
        p.append(stats)
    ud = {"TestMarker": TEST_MARKER_LINE}
    if user_defined:
        ud.update(user_defined)
    for k, v in ud.items():
        if isinstance(v, bool):
            p.append('<meta:user-defined meta:name="%s" meta:value-type="boolean">%s</meta:user-defined>'
                     % (xml_attr(k), "true" if v else "false"))
        elif isinstance(v, (int, float)):
            p.append('<meta:user-defined meta:name="%s" meta:value-type="float">%s</meta:user-defined>'
                     % (xml_attr(k), repr(v)))
        else:
            p.append('<meta:user-defined meta:name="%s" meta:value-type="string">%s</meta:user-defined>'
                     % (xml_attr(k), e(v)))
        texts.add(k)
        texts.add(v)
    p.append("</office:meta></office:document-meta>")
    return "".join(p)


def _settings_xml(version: str, active_table: Optional[str] = None) -> str:
    p = [_XML_DECL, '<office:document-settings %s office:version="%s"><office:settings>' % (_NS_ATTRS, version),
         '<config:config-item-set config:name="ooo:view-settings">',
         '<config:config-item config:name="VisibleAreaTop" config:type="int">0</config:config-item>',
         '<config:config-item config:name="VisibleAreaLeft" config:type="int">0</config:config-item>']
    if active_table is not None:
        p.append('<config:config-item-map-indexed config:name="Views"><config:config-item-map-entry>'
                 '<config:config-item config:name="ViewId" config:type="string">view1</config:config-item>'
                 '<config:config-item config:name="ActiveTable" config:type="string">%s</config:config-item>'
                 '</config:config-item-map-entry></config:config-item-map-indexed>' % xml_escape(active_table))
    p.append("</config:config-item-set></office:settings></office:document-settings>")
    return "".join(p)


def _manifest_xml(version: str, mime: str, parts: Sequence[tuple]) -> str:
    p = [_XML_DECL, '<manifest:manifest xmlns:manifest="%s" manifest:version="%s">' % (_NS_MANIFEST, version),
         '<manifest:file-entry manifest:full-path="/" manifest:version="%s" manifest:media-type="%s"/>'
         % (version, mime)]
    for name, mt in parts:
        p.append('<manifest:file-entry manifest:full-path="%s" manifest:media-type="%s"/>' % (xml_attr(name), mt))
    p.append("</manifest:manifest>")
    return "".join(p)


def _package(mime: str, version: str, content: str, styles: str, meta: str, settings: str,
             dt: Optional[_dt.datetime]) -> bytes:
    zb = ZipBuilder(dt)
    zb.add("mimetype", mime.encode("ascii"), compress=False)
    parts = [("content.xml", content), ("styles.xml", styles), ("meta.xml", meta), ("settings.xml", settings)]
    for name, data in parts:
        zb.add(name, data)
    zb.add("META-INF/manifest.xml", _manifest_xml(version, mime, [(n, "text/xml") for n, _d in parts]))
    return zb.bytes()


def _check_version(v: str) -> str:
    v = str(v)
    if v not in ("1.2", "1.3"):
        raise ValueError("odf_version 只支持 '1.2' 或 '1.3'")
    return v


def _marker_desc(description: str, marker: bool) -> str:
    if marker and TEST_MARKER not in (description or ""):
        return (description + " " if description else "") + TEST_MARKER_LINE
    return description


# ---------------------------------------------------------------------------
# ODT
# ---------------------------------------------------------------------------

class _TextStyles:
    """按 (bold, italic, underline, hidden) 组合生成自动文字样式 T1..Tn。"""

    def __init__(self):
        self.map: dict = {}

    def get(self, bold=False, italic=False, underline=False, hidden=False) -> Optional[str]:
        key = (bool(bold), bool(italic), bool(underline), bool(hidden))
        if not any(key):
            return None
        if key not in self.map:
            self.map[key] = "T%d" % (len(self.map) + 1)
        return self.map[key]

    @staticmethod
    def props(key) -> str:
        b, i, u, h = key
        a = []
        if b:
            a.append('fo:font-weight="bold" style:font-weight-asian="bold" style:font-weight-complex="bold"')
        if i:
            a.append('fo:font-style="italic" style:font-style-asian="italic" style:font-style-complex="italic"')
        if u:
            a.append('style:text-underline-style="solid" style:text-underline-width="auto" '
                     'style:text-underline-color="font-color"')
        if h:
            a.append('text:display="none"')
        return " ".join(a)

    def xml(self) -> str:
        return "".join('<style:style style:name="%s" style:family="text"><style:text-properties %s/></style:style>'
                       % (name, self.props(key)) for key, name in self.map.items())


def _norm_runs(block: dict) -> list:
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
            t, fmt = r
            out.append((str(t), dict(fmt or {})))
    return out


def _annotation_xml(c: Any, texts: _Texts, dt) -> str:
    if isinstance(c, str):
        c = {"text": c}
    author = c.get("author", "")
    date = c.get("date") or dt
    body = c.get("text", "")
    texts.add(author)
    texts.add(body)
    paras = "".join("<text:p>%s</text:p>" % _odf_inline(line) for line in str(body).split("\n"))
    return ("<office:annotation>%s<dc:date>%s</dc:date>%s</office:annotation>"
            % ("<dc:creator>%s</dc:creator>" % xml_escape(author) if author else "", _odf_date(date), paras))


def make_odt(blocks: Iterable, *, title: str = "", subject: str = "", description: str = "",
             keywords: Sequence[str] = (), author: str = "", initial_creator: Optional[str] = None,
             generator: str = DEFAULT_GENERATOR, created: Optional[_dt.datetime] = None,
             modified: Optional[_dt.datetime] = None, editing_cycles: int = 1,
             user_defined: Optional[dict] = None, header: Optional[str] = None, footer: Optional[str] = None,
             language: str = "zh-CN", odf_version: str = "1.2", marker: bool = True,
             path=None) -> Artifact:
    """生成 ODF 文字文档（.odt）。

    参数：
      blocks   正文块列表，每项为：
               - str                                       普通段落
               - {"type": "heading", "text": str, "level": 1~10}   标题（text:h，样式 Heading_20_N）
               - {"type": "paragraph", "text": str 或 "runs": [...], "bold": bool,
                  "hidden": bool, "comment": 批注或批注列表}
                 runs 每项为 str、(文字, {"bold","italic","underline","hidden"}) 或 {"text":..., "bold":...}；
                 hidden=True 时整段使用 text:display="none" 的段落样式（隐藏段落）；
                 批注为 str 或 {"author", "text", "date"}，写成段首的 office:annotation。
               - {"type": "hidden", "text": str}              隐藏段落（同 paragraph + hidden=True）
               - {"type": "table", "rows": [[单元格文字, ...], ...], "header": bool(默认 True),
                  "name": "表格1"}                              表格（首行可作为 table:table-header-rows）
               - {"type": "page_break"}                       分页（下一段 fo:break-before="page"）
      title/subject/description/keywords  meta.xml 的 dc:title / dc:subject / dc:description / meta:keyword
      author           dc:creator（最后修改人）
      initial_creator  meta:initial-creator（默认同 author）
      generator        meta:generator
      created/modified meta:creation-date / dc:date（默认 DEFAULT_DT；modified 默认同 created）
      editing_cycles   meta:editing-cycles
      user_defined     {名称: 值} 自定义属性（meta:user-defined；总会附加 TestMarker）
      header/footer    页眉 / 页脚文字（写在 styles.xml 的母版页 Standard 上）
      language         dc:language
      odf_version      "1.2" 或 "1.3"（office:version 与 manifest:version）
      marker           True 时正文末尾加测试标记段落，并在 dc:description 追加标记
      path             给出时同时写盘

    返回：Artifact(ext="odt")，texts 含全部正文、表格、批注、隐藏段落、页眉页脚和属性值。
    """
    ver = _check_version(odf_version)
    dt = created or DEFAULT_DT
    texts = _Texts()
    ts = _TextStyles()
    body: list = []
    para_count = 0
    table_count = 0
    word_like = 0
    pending_break = False
    blocks = list(blocks)
    if marker:
        blocks.append(TEST_MARKER_LINE)
    for b in blocks:
        if isinstance(b, str):
            b = {"type": "paragraph", "text": b}
        typ = b.get("type", "paragraph")
        if typ == "page_break":
            pending_break = True
            continue
        if typ == "heading":
            lvl = max(1, min(10, int(b.get("level", 1))))
            txt = str(b.get("text", ""))
            texts.add(txt)
            word_like += len(txt)
            style = "Heading_20_%d" % lvl
            if pending_break:
                style = "PB_H%d" % lvl
                pending_break = False
            body.append('<text:h text:style-name="%s" text:outline-level="%d">%s</text:h>'
                        % (style, lvl, _odf_inline(txt)))
            para_count += 1
            continue
        if typ == "table":
            rows = [list(r) for r in b.get("rows", [])]
            if not rows:
                continue
            table_count += 1
            ncols = max(len(r) for r in rows)
            name = b.get("name") or "表格%d" % table_count
            texts.add(name)
            hdr = b.get("header", True)
            t = ['<table:table table:name="%s" table:style-name="Tbl">' % xml_attr(name),
                 '<table:table-column table:style-name="TblCol" table:number-columns-repeated="%d"/>' % ncols]

            def row_xml(r, is_hdr):
                cells = []
                for ci in range(ncols):
                    v = r[ci] if ci < len(r) else ""
                    v = "" if v is None else str(v)
                    texts.add(v)
                    cells.append('<table:table-cell table:style-name="TblCell" office:value-type="string">'
                                 '<text:p text:style-name="%s">%s</text:p></table:table-cell>'
                                 % ("Table_20_Heading" if is_hdr else "Table_20_Contents", _odf_inline(v)))
                return "<table:table-row>%s</table:table-row>" % "".join(cells)

            start = 0
            if hdr:
                t.append("<table:table-header-rows>%s</table:table-header-rows>" % row_xml(rows[0], True))
                start = 1
            for r in rows[start:]:
                t.append(row_xml(r, False))
            t.append("</table:table>")
            body.append("".join(t))
            continue
        # 段落 / 隐藏段落
        hidden = bool(b.get("hidden")) or typ == "hidden"
        pbold = bool(b.get("bold"))
        if hidden:
            pstyle = "P_hidden"
        elif pbold:
            pstyle = "P_bold"
        else:
            pstyle = "Standard"
        if pending_break:
            pstyle = {"P_hidden": "PB_hidden", "P_bold": "PB_bold"}.get(pstyle, "PB")
            pending_break = False
        inner = []
        comments = b.get("comment")
        if comments:
            if not isinstance(comments, list):
                comments = [comments]
            for c in comments:
                inner.append(_annotation_xml(c, texts, dt))
        for txt, fmt in _norm_runs(b):
            texts.add(txt)
            word_like += len(txt)
            sname = ts.get(fmt.get("bold"), fmt.get("italic"), fmt.get("underline"), fmt.get("hidden"))
            if sname:
                inner.append('<text:span text:style-name="%s">%s</text:span>' % (sname, _odf_inline(txt)))
            else:
                inner.append(_odf_inline(txt))
        body.append('<text:p text:style-name="%s">%s</text:p>' % (pstyle, "".join(inner)))
        para_count += 1

    bold_props = _TextStyles.props((True, False, False, False))
    auto = ['<office:automatic-styles>',
            '<style:style style:name="Tbl" style:family="table"><style:table-properties style:width="16.5cm" '
            'table:align="margins"/></style:style>',
            '<style:style style:name="TblCol" style:family="table-column"><style:table-column-properties/>'
            '</style:style>',
            '<style:style style:name="TblCell" style:family="table-cell"><style:table-cell-properties '
            'fo:padding="0.097cm" fo:border="0.5pt solid #000000"/></style:style>',
            '<style:style style:name="P_hidden" style:family="paragraph" style:parent-style-name="Standard">'
            '<style:text-properties text:display="none"/></style:style>',
            '<style:style style:name="P_bold" style:family="paragraph" style:parent-style-name="Standard">'
            '<style:text-properties %s/></style:style>' % bold_props,
            '<style:style style:name="PB" style:family="paragraph" style:parent-style-name="Standard">'
            '<style:paragraph-properties fo:break-before="page"/></style:style>',
            '<style:style style:name="PB_hidden" style:family="paragraph" style:parent-style-name="Standard">'
            '<style:paragraph-properties fo:break-before="page"/><style:text-properties text:display="none"/>'
            '</style:style>',
            '<style:style style:name="PB_bold" style:family="paragraph" style:parent-style-name="Standard">'
            '<style:paragraph-properties fo:break-before="page"/><style:text-properties %s/></style:style>'
            % bold_props]
    for lvl in range(1, 11):
        auto.append('<style:style style:name="PB_H%d" style:family="paragraph" style:parent-style-name="Heading_20_%d">'
                    '<style:paragraph-properties fo:break-before="page"/></style:style>' % (lvl, lvl))
    auto.append(ts.xml())
    auto.append("</office:automatic-styles>")

    content = "".join([_XML_DECL, '<office:document-content %s office:version="%s">' % (_NS_ATTRS, ver),
                       "<office:scripts/>", _FONT_DECLS, "".join(auto),
                       "<office:body><office:text>", "".join(body), "</office:text></office:body>",
                       "</office:document-content>"])

    # styles.xml
    heading_styles = []
    sizes = {1: "18pt", 2: "16pt", 3: "14pt"}
    for lvl in range(1, 11):
        heading_styles.append(
            '<style:style style:name="Heading_20_%d" style:display-name="Heading %d" style:family="paragraph" '
            'style:parent-style-name="Heading" style:next-style-name="Standard" style:default-outline-level="%d" '
            'style:class="text"><style:text-properties fo:font-size="%s" fo:font-weight="bold" '
            'style:font-size-asian="%s" style:font-weight-asian="bold" style:font-weight-complex="bold"/>'
            '</style:style>' % (lvl, lvl, lvl, sizes.get(lvl, "12pt"), sizes.get(lvl, "12pt")))
    hf = []
    if header:
        texts.add(header)
        hf.append('<style:header><text:p text:style-name="Header">%s</text:p></style:header>' % _odf_inline(header))
    if footer:
        texts.add(footer)
        hf.append('<style:footer><text:p text:style-name="Footer">%s</text:p></style:footer>' % _odf_inline(footer))
    styles = "".join([
        _XML_DECL, '<office:document-styles %s office:version="%s">' % (_NS_ATTRS, ver), _FONT_DECLS,
        "<office:styles>",
        '<style:default-style style:family="paragraph"><style:paragraph-properties style:writing-mode="page"/>'
        '<style:text-properties %s fo:font-size="10.5pt" style:font-size-asian="10.5pt" '
        'style:font-size-complex="10.5pt"/></style:default-style>' % _TEXT_PROPS_CJK,
        '<style:default-style style:family="table"><style:table-properties table:border-model="collapsing"/>'
        '</style:default-style>',
        '<style:style style:name="Standard" style:family="paragraph" style:class="text">'
        '<style:paragraph-properties fo:margin-top="0cm" fo:margin-bottom="0.212cm" fo:line-height="115%"/>'
        '</style:style>',
        '<style:style style:name="Heading" style:family="paragraph" style:parent-style-name="Standard" '
        'style:next-style-name="Standard" style:class="text"><style:paragraph-properties fo:margin-top="0.423cm" '
        'fo:margin-bottom="0.212cm" fo:keep-with-next="always"/></style:style>',
        "".join(heading_styles),
        '<style:style style:name="Table_20_Contents" style:display-name="Table Contents" style:family="paragraph" '
        'style:parent-style-name="Standard" style:class="extra"/>',
        '<style:style style:name="Table_20_Heading" style:display-name="Table Heading" style:family="paragraph" '
        'style:parent-style-name="Table_20_Contents" style:class="extra"><style:paragraph-properties '
        'fo:text-align="center"/><style:text-properties fo:font-weight="bold" style:font-weight-asian="bold"/>'
        '</style:style>',
        '<style:style style:name="Header" style:family="paragraph" style:parent-style-name="Standard" '
        'style:class="extra"><style:paragraph-properties fo:text-align="center"/></style:style>',
        '<style:style style:name="Footer" style:family="paragraph" style:parent-style-name="Standard" '
        'style:class="extra"><style:paragraph-properties fo:text-align="center"/></style:style>',
        "</office:styles>",
        '<office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties '
        'fo:page-width="21.001cm" fo:page-height="29.7cm" style:print-orientation="portrait" fo:margin-top="2cm" '
        'fo:margin-bottom="2cm" fo:margin-left="2.2cm" fo:margin-right="2.2cm" style:writing-mode="lr-tb"/>'
        '<style:header-style><style:header-footer-properties fo:min-height="0cm" fo:margin-bottom="0.3cm"/>'
        '</style:header-style><style:footer-style><style:header-footer-properties fo:min-height="0cm" '
        'fo:margin-top="0.3cm"/></style:footer-style></style:page-layout></office:automatic-styles>',
        '<office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1">%s'
        '</style:master-page></office:master-styles>' % "".join(hf),
        "</office:document-styles>"])

    stats = ('<meta:document-statistic meta:table-count="%d" meta:paragraph-count="%d" meta:character-count="%d"/>'
             % (table_count, para_count, word_like))
    meta = _meta_xml(ver, title, subject, _marker_desc(description, marker), keywords, author, initial_creator,
                     generator, created, modified, editing_cycles, user_defined, language, texts, stats)
    data = _package(MIME_ODT, ver, content, styles, meta, _settings_xml(ver), created)
    art = Artifact(data=data, texts=list(texts), ext="odt",
                   meta={"mimetype": MIME_ODT, "odf_version": ver, "paragraphs": para_count, "tables": table_count})
    save(art, path)
    return art


# ---------------------------------------------------------------------------
# ODS
# ---------------------------------------------------------------------------

def _col_letters(idx: int) -> str:
    s = ""
    idx += 1
    while idx:
        idx, r = divmod(idx - 1, 26)
        s = chr(65 + r) + s
    return s


def _parse_ref(ref: str) -> tuple:
    ref = ref.strip().upper().replace("$", "")
    col = 0
    i = 0
    while i < len(ref) and ref[i].isalpha():
        col = col * 26 + (ord(ref[i]) - 64)
        i += 1
    return int(ref[i:]) - 1, col - 1


def _norm_merge(m) -> tuple:
    if isinstance(m, str):
        a, _, b = m.partition(":")
        r1, c1 = _parse_ref(a)
        r2, c2 = _parse_ref(b or a)
        return r1, c1, r2, c2
    r1, c1, r2, c2 = m
    return int(r1), int(c1), int(r2), int(c2)


def _fmt_num(v) -> str:
    if isinstance(v, bool):
        return "1" if v else "0"
    if isinstance(v, int):
        return str(v)
    r = repr(float(v))
    return r[:-2] if r.endswith(".0") else r


def _cell_xml(v: Any, span: Optional[tuple], texts: _Texts, dt) -> str:
    attrs = []
    comment = None
    formula = None
    display = None
    if isinstance(v, dict):
        comment = v.get("comment")
        formula = v.get("formula")
        display = v.get("text")
        v = v.get("value")
    if span:
        rs, cs = span
        if cs > 1:
            attrs.append('table:number-columns-spanned="%d"' % cs)
        if rs > 1:
            attrs.append('table:number-rows-spanned="%d"' % rs)
    if formula:
        f = str(formula)
        if not f.startswith("of:"):
            f = "of:" + (f if f.startswith("=") else "=" + f)
        attrs.append('table:formula="%s"' % xml_attr(f))
        texts.add(f)
    if v is None:
        text = display
    elif isinstance(v, bool):
        attrs.append('office:value-type="boolean" office:boolean-value="%s"' % ("true" if v else "false"))
        text = display if display is not None else ("TRUE" if v else "FALSE")
    elif isinstance(v, (int, float)):
        attrs.append('office:value-type="float" office:value="%s"' % _fmt_num(v))
        text = display if display is not None else _fmt_num(v)
    elif isinstance(v, _dt.datetime):
        attrs.append('table:style-name="ce_dt" office:value-type="date" office:date-value="%s"'
                     % v.replace(tzinfo=None).strftime("%Y-%m-%dT%H:%M:%S"))
        text = display if display is not None else v.strftime("%Y-%m-%d %H:%M:%S")
    elif isinstance(v, _dt.date):
        attrs.append('table:style-name="ce_date" office:value-type="date" office:date-value="%s"' % v.isoformat())
        text = display if display is not None else v.isoformat()
    else:
        attrs.append('office:value-type="string"')
        text = display if display is not None else str(v)
    inner = ""
    if comment:
        inner += _annotation_xml(comment, texts, dt)
    if text is not None and str(text) != "":
        texts.add(text)
        inner += "".join("<text:p>%s</text:p>" % _odf_inline(line) for line in str(text).split("\n"))
    a = (" " + " ".join(attrs)) if attrs else ""
    if not inner:
        return "<table:table-cell%s/>" % a
    return "<table:table-cell%s>%s</table:table-cell>" % (a, inner)


def make_ods(sheets: Sequence[dict], *, title: str = "", subject: str = "", description: str = "",
             keywords: Sequence[str] = (), author: str = "", initial_creator: Optional[str] = None,
             generator: str = DEFAULT_GENERATOR, created: Optional[_dt.datetime] = None,
             modified: Optional[_dt.datetime] = None, editing_cycles: int = 1,
             user_defined: Optional[dict] = None, language: str = "zh-CN", odf_version: str = "1.2",
             marker: bool = True, path=None) -> Artifact:
    """生成 ODF 电子表格（.ods）。

    参数：
      sheets   工作表列表，每项：
               {"name": 表名, "rows": [[单元格, ...], ...],
                "hidden": bool        隐藏工作表（table:table 的样式 style:table-properties table:display="false"）,
                "merges": [(r1, c1, r2, c2) 0 起含端点 或 "A1:C1", ...]  合并单元格
                          （左上格 table:number-columns-spanned / number-rows-spanned，其余为 table:covered-table-cell）,
                "col_widths": [厘米, ...]（默认每列 3.2cm）, "hidden_rows": [行号0起], "hidden_cols": [列号0起]
                          （table:visibility="collapse"）}
               单元格值：None 空；str 字符串；int/float 数字（office:value-type="float"）；bool 布尔；
               datetime.date / datetime.datetime 日期（office:date-value，带日期数据样式）；
               dict {"value": 值, "formula": "SUM([.B2:.B4])" 或 "of:=...", "comment": 批注, "text": 显示文字}。
               公式只写不算，"value" 是缓存值（由调用方给出）。
      其余属性参数同 make_odt。至少要有一个不隐藏的工作表（settings.xml 的 ActiveTable 指向第一个可见表）。
      marker   True 时在第一个可见表的数据下方空一行写测试标记，并在 dc:description 追加标记。

    返回：Artifact(ext="ods")，texts 含表名、所有单元格显示文字、公式、批注与属性值。
    """
    ver = _check_version(odf_version)
    dt = created or DEFAULT_DT
    texts = _Texts()
    sheets = [dict(s) for s in sheets]
    if not sheets:
        raise ValueError("至少需要一个工作表")
    visible = [s for s in sheets if not s.get("hidden")]
    if not visible:
        raise ValueError("至少需要一个不隐藏的工作表")
    if marker:
        v0 = visible[0]
        rows = [list(r) for r in v0.get("rows", [])]
        rows += [[], [TEST_MARKER_LINE]]
        v0["rows"] = rows
    names = set()
    col_styles: dict = {}
    tables = []
    for si, sh in enumerate(sheets):
        name = str(sh.get("name") or "Sheet%d" % (si + 1))
        if name in names:
            raise ValueError("工作表名重复：%s" % name)
        names.add(name)
        texts.add(name)
        rows = [list(r) for r in sh.get("rows", [])]
        ncols = max([len(r) for r in rows] + [1])
        merges = [_norm_merge(m) for m in sh.get("merges", [])]
        span_at = {}
        covered = set()
        for r1, c1, r2, c2 in merges:
            if r2 < r1 or c2 < c1:
                raise ValueError("合并区域无效：%r" % ((r1, c1, r2, c2),))
            span_at[(r1, c1)] = (r2 - r1 + 1, c2 - c1 + 1)
            for rr in range(r1, r2 + 1):
                for cc in range(c1, c2 + 1):
                    if (rr, cc) != (r1, c1):
                        covered.add((rr, cc))
            ncols = max(ncols, c2 + 1)
        nrows = max([len(rows)] + [m[2] + 1 for m in merges])
        widths = list(sh.get("col_widths") or [])
        hcols = set(sh.get("hidden_cols") or [])
        hrows = set(sh.get("hidden_rows") or [])
        t = ['<table:table table:name="%s" table:style-name="%s">'
             % (xml_attr(name), "ta_hidden" if sh.get("hidden") else "ta1")]
        for ci in range(ncols):
            w = widths[ci] if ci < len(widths) and widths[ci] else 3.2
            key = "%.3f" % float(w)
            if key not in col_styles:
                col_styles[key] = "co%d" % (len(col_styles) + 1)
            vis = ' table:visibility="collapse"' if ci in hcols else ""
            t.append('<table:table-column table:style-name="%s"%s table:default-cell-style-name="Default"/>'
                     % (col_styles[key], vis))
        for ri in range(nrows):
            r = rows[ri] if ri < len(rows) else []
            vis = ' table:visibility="collapse"' if ri in hrows else ""
            cells = []
            for ci in range(ncols):
                if (ri, ci) in covered:
                    cells.append("<table:covered-table-cell/>")
                    continue
                v = r[ci] if ci < len(r) else None
                cells.append(_cell_xml(v, span_at.get((ri, ci)), texts, dt))
            t.append('<table:table-row table:style-name="ro1"%s>%s</table:table-row>' % (vis, "".join(cells)))
        t.append("</table:table>")
        tables.append("".join(t))

    auto = ["<office:automatic-styles>"]
    for key, nm in col_styles.items():
        auto.append('<style:style style:name="%s" style:family="table-column"><style:table-column-properties '
                    'fo:break-before="auto" style:column-width="%scm"/></style:style>' % (nm, key))
    auto += [
        '<style:style style:name="ro1" style:family="table-row"><style:table-row-properties '
        'style:row-height="0.452cm" fo:break-before="auto" style:use-optimal-row-height="true"/></style:style>',
        '<style:style style:name="ta1" style:family="table" style:master-page-name="Default">'
        '<style:table-properties table:display="true" style:writing-mode="lr-tb"/></style:style>',
        '<style:style style:name="ta_hidden" style:family="table" style:master-page-name="Default">'
        '<style:table-properties table:display="false" style:writing-mode="lr-tb"/></style:style>',
        '<number:date-style style:name="N_DATE"><number:year number:style="long"/><number:text>-</number:text>'
        '<number:month number:style="long"/><number:text>-</number:text><number:day number:style="long"/>'
        '</number:date-style>',
        '<number:date-style style:name="N_DT"><number:year number:style="long"/><number:text>-</number:text>'
        '<number:month number:style="long"/><number:text>-</number:text><number:day number:style="long"/>'
        '<number:text> </number:text><number:hours number:style="long"/><number:text>:</number:text>'
        '<number:minutes number:style="long"/><number:text>:</number:text><number:seconds number:style="long"/>'
        '</number:date-style>',
        '<style:style style:name="ce_date" style:family="table-cell" style:parent-style-name="Default" '
        'style:data-style-name="N_DATE"/>',
        '<style:style style:name="ce_dt" style:family="table-cell" style:parent-style-name="Default" '
        'style:data-style-name="N_DT"/>',
        "</office:automatic-styles>"]
    content = "".join([_XML_DECL, '<office:document-content %s office:version="%s">' % (_NS_ATTRS, ver),
                       "<office:scripts/>", _FONT_DECLS, "".join(auto),
                       "<office:body><office:spreadsheet>", "".join(tables),
                       "</office:spreadsheet></office:body></office:document-content>"])
    styles = "".join([
        _XML_DECL, '<office:document-styles %s office:version="%s">' % (_NS_ATTRS, ver), _FONT_DECLS,
        "<office:styles>",
        '<style:default-style style:family="table-cell"><style:paragraph-properties style:tab-stop-distance="1.25cm"/>'
        '<style:text-properties %s/></style:default-style>' % _TEXT_PROPS_CJK,
        '<number:number-style style:name="N0"><number:number number:min-integer-digits="1"/></number:number-style>',
        '<style:style style:name="Default" style:family="table-cell"/>',
        "</office:styles>",
        '<office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties '
        'style:writing-mode="lr-tb"/></style:page-layout></office:automatic-styles>',
        '<office:master-styles><style:master-page style:name="Default" style:page-layout-name="pm1"/>'
        '</office:master-styles>',
        "</office:document-styles>"])
    meta = _meta_xml(ver, title, subject, _marker_desc(description, marker), keywords, author, initial_creator,
                     generator, created, modified, editing_cycles, user_defined, language, texts,
                     '<meta:document-statistic meta:table-count="%d"/>' % len(sheets))
    active = str(visible[0].get("name") or "Sheet%d" % (sheets.index(visible[0]) + 1))
    data = _package(MIME_ODS, ver, content, styles, meta, _settings_xml(ver, active_table=active), created)
    art = Artifact(data=data, texts=list(texts), ext="ods",
                   meta={"mimetype": MIME_ODS, "odf_version": ver,
                         "sheets": [{"name": str(s.get("name") or "Sheet%d" % (i + 1)), "hidden": bool(s.get("hidden"))}
                                    for i, s in enumerate(sheets)]})
    save(art, path)
    return art


# ---------------------------------------------------------------------------
# ODP
# ---------------------------------------------------------------------------

def _lines(v) -> list:
    if v is None:
        return []
    if isinstance(v, str):
        return v.split("\n")
    return [str(x) for x in v]


def make_odp(slides: Sequence[dict], *, title: str = "", subject: str = "", description: str = "",
             keywords: Sequence[str] = (), author: str = "", initial_creator: Optional[str] = None,
             generator: str = DEFAULT_GENERATOR, created: Optional[_dt.datetime] = None,
             modified: Optional[_dt.datetime] = None, editing_cycles: int = 1,
             user_defined: Optional[dict] = None, language: str = "zh-CN", odf_version: str = "1.2",
             page_width_cm: float = 28.0, page_height_cm: float = 15.75, marker: bool = True,
             path=None) -> Artifact:
    """生成 ODF 演示文稿（.odp）。

    参数：
      slides   幻灯片列表，每项：
               {"title": 标题文字（presentation:class="title" 的文本框）,
                "body": str（\\n 分行）或 [行, ...]（正文文本框，每行一个 text:p）,
                "boxes": [{"text": str, "x": cm, "y": cm, "w": cm, "h": cm}, ...]  额外文本框（可选）,
                "notes": 演讲者备注（presentation:notes 内 presentation:class="notes" 的文本框）,
                "hidden": bool  隐藏幻灯片（drawing-page 样式上 presentation:visibility="hidden"）,
                "name": draw:name（默认 page1、page2 ...）}
      page_width_cm / page_height_cm  页面尺寸（默认 16:9，28cm × 15.75cm）
      其余属性参数同 make_odt。
      marker   True 时在第一张幻灯片底部加一个写有测试标记的小文本框，并在 dc:description 追加标记。

    返回：Artifact(ext="odp")，texts 含全部标题、正文、文本框、备注（含隐藏页）与属性值；
          meta["slides"] 给出每页 name / hidden / has_notes。
    """
    ver = _check_version(odf_version)
    texts = _Texts()
    slides = [dict(s) for s in slides]
    if not slides:
        raise ValueError("至少需要一张幻灯片")
    W, H = float(page_width_cm), float(page_height_cm)
    pages = []
    smeta = []

    def frame(cls, x, y, w, h, lines, pstyle, extra=""):
        paras = "".join('<text:p text:style-name="%s">%s</text:p>' % (pstyle, _odf_inline(l)) for l in lines)
        cattr = ' presentation:class="%s" presentation:user-transformed="true"' % cls if cls else ""
        return ('<draw:frame draw:style-name="gr1" draw:text-style-name="P_frame" draw:layer="layout" '
                'svg:width="%.3fcm" svg:height="%.3fcm" svg:x="%.3fcm" svg:y="%.3fcm"%s%s>'
                '<draw:text-box>%s</draw:text-box></draw:frame>' % (w, h, x, y, cattr, extra, paras))

    for i, s in enumerate(slides):
        name = str(s.get("name") or "page%d" % (i + 1))
        hidden = bool(s.get("hidden"))
        shapes = []
        if s.get("title"):
            t = str(s["title"])
            texts.add(t)
            shapes.append(frame("title", 1.4, 0.6, W - 2.8, 2.4, [t], "P_title"))
        body = _lines(s.get("body"))
        if body:
            for l in body:
                texts.add(l)
            shapes.append(frame(None, 1.4, 3.4, W - 2.8, H - 5.4, body, "P_body"))
        for bx in s.get("boxes") or []:
            bl = _lines(bx.get("text"))
            for l in bl:
                texts.add(l)
            shapes.append(frame(None, float(bx.get("x", 1.4)), float(bx.get("y", H - 3.0)),
                                float(bx.get("w", W - 2.8)), float(bx.get("h", 1.6)), bl, "P_body"))
        if marker and i == 0:
            texts.add(TEST_MARKER_LINE)
            shapes.append(frame(None, 1.4, H - 1.6, W - 2.8, 1.0, [TEST_MARKER_LINE], "P_small"))
        notes_xml = ""
        notes = _lines(s.get("notes"))
        if notes:
            for l in notes:
                texts.add(l)
            paras = "".join('<text:p text:style-name="P_notes">%s</text:p>' % _odf_inline(l) for l in notes)
            notes_xml = ('<presentation:notes draw:style-name="dp_notes">'
                         '<draw:page-thumbnail draw:style-name="gr_thumb" draw:layer="layout" svg:width="14cm" '
                         'svg:height="7.875cm" svg:x="3.5cm" svg:y="2cm" draw:page-number="%d" '
                         'presentation:class="page"/>'
                         '<draw:frame presentation:style-name="pr_notes" draw:layer="layout" svg:width="16.8cm" '
                         'svg:height="13.5cm" svg:x="2.1cm" svg:y="11cm" presentation:class="notes" '
                         'presentation:user-transformed="true"><draw:text-box>%s</draw:text-box></draw:frame>'
                         '</presentation:notes>' % (i + 1, paras))
        pages.append('<draw:page draw:name="%s" draw:style-name="%s" draw:master-page-name="Default">%s%s</draw:page>'
                     % (xml_attr(name), "dp_hidden" if hidden else "dp1", "".join(shapes), notes_xml))
        smeta.append({"name": name, "hidden": hidden, "has_notes": bool(notes)})

    auto = ("<office:automatic-styles>"
            '<style:style style:name="dp1" style:family="drawing-page"><style:drawing-page-properties '
            'presentation:visibility="visible" presentation:background-visible="true" '
            'presentation:background-objects-visible="true"/></style:style>'
            '<style:style style:name="dp_hidden" style:family="drawing-page"><style:drawing-page-properties '
            'presentation:visibility="hidden" presentation:background-visible="true" '
            'presentation:background-objects-visible="true"/></style:style>'
            '<style:style style:name="dp_notes" style:family="drawing-page"/>'
            '<style:style style:name="gr1" style:family="graphic"><style:graphic-properties draw:stroke="none" '
            'draw:fill="none" draw:auto-grow-height="false" fo:min-height="0cm" fo:padding-top="0.1cm" '
            'fo:padding-bottom="0.1cm" fo:padding-left="0.2cm" fo:padding-right="0.2cm" '
            'draw:textarea-vertical-align="top"/></style:style>'
            '<style:style style:name="gr_thumb" style:family="graphic"><style:graphic-properties '
            'draw:stroke="solid"/></style:style>'
            '<style:style style:name="pr_notes" style:family="presentation"><style:graphic-properties '
            'draw:fill="none" draw:stroke="none"/></style:style>'
            '<style:style style:name="P_frame" style:family="paragraph"><style:paragraph-properties '
            'fo:text-align="start"/></style:style>'
            '<style:style style:name="P_title" style:family="paragraph"><style:text-properties fo:font-size="30pt" '
            'style:font-size-asian="30pt" fo:font-weight="bold" style:font-weight-asian="bold"/></style:style>'
            '<style:style style:name="P_body" style:family="paragraph"><style:paragraph-properties '
            'fo:margin-bottom="0.2cm"/><style:text-properties fo:font-size="20pt" style:font-size-asian="20pt"/>'
            '</style:style>'
            '<style:style style:name="P_small" style:family="paragraph"><style:text-properties fo:font-size="10pt" '
            'style:font-size-asian="10pt"/></style:style>'
            '<style:style style:name="P_notes" style:family="paragraph"><style:text-properties fo:font-size="12pt" '
            'style:font-size-asian="12pt"/></style:style>'
            "</office:automatic-styles>")
    content = "".join([_XML_DECL, '<office:document-content %s office:version="%s">' % (_NS_ATTRS, ver),
                       "<office:scripts/>", _FONT_DECLS, auto,
                       "<office:body><office:presentation>", "".join(pages),
                       "</office:presentation></office:body></office:document-content>"])
    styles = "".join([
        _XML_DECL, '<office:document-styles %s office:version="%s">' % (_NS_ATTRS, ver), _FONT_DECLS,
        "<office:styles>",
        '<style:default-style style:family="graphic"><style:graphic-properties draw:fill-color="#729fcf" '
        'draw:stroke-color="#3465a4"/><style:paragraph-properties style:writing-mode="lr-tb"/>'
        '<style:text-properties %s fo:font-size="18pt" style:font-size-asian="18pt"/></style:default-style>'
        % _TEXT_PROPS_CJK,
        "</office:styles>",
        '<office:automatic-styles>'
        '<style:page-layout style:name="PM1"><style:page-layout-properties fo:margin-top="0cm" fo:margin-bottom="0cm" '
        'fo:margin-left="0cm" fo:margin-right="0cm" fo:page-width="%.3fcm" fo:page-height="%.3fcm" '
        'style:print-orientation="landscape"/></style:page-layout>'
        '<style:page-layout style:name="PM2"><style:page-layout-properties fo:margin-top="0cm" fo:margin-bottom="0cm" '
        'fo:margin-left="0cm" fo:margin-right="0cm" fo:page-width="21cm" fo:page-height="29.7cm" '
        'style:print-orientation="portrait"/></style:page-layout>'
        '<style:style style:name="Mdp1" style:family="drawing-page"><style:drawing-page-properties '
        'draw:background-size="border" draw:fill="none"/></style:style>'
        '</office:automatic-styles>' % (W, H),
        '<office:master-styles><style:master-page style:name="Default" style:page-layout-name="PM1" '
        'draw:style-name="Mdp1"><presentation:notes style:page-layout-name="PM2"/></style:master-page>'
        '</office:master-styles>',
        "</office:document-styles>"])
    meta = _meta_xml(ver, title, subject, _marker_desc(description, marker), keywords, author, initial_creator,
                     generator, created, modified, editing_cycles, user_defined, language, texts,
                     '<meta:document-statistic meta:object-count="%d"/>' % len(slides))
    data = _package(MIME_ODP, ver, content, styles, meta, _settings_xml(ver), created)
    art = Artifact(data=data, texts=list(texts), ext="odp",
                   meta={"mimetype": MIME_ODP, "odf_version": ver, "slides": smeta})
    save(art, path)
    return art
