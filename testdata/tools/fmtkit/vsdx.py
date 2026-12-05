"""Visio 2013+ 绘图（.vsdx，OPC 包）写入器。

包结构：
  [Content_Types].xml
  _rels/.rels                          → visio/document.xml（.../visio/2010/relationships/document）、docProps
  docProps/core.xml、docProps/app.xml
  visio/document.xml                   VisioDocument：DocumentSettings、Colors、FaceNames、StyleSheets
  visio/_rels/document.xml.rels        → pages/pages.xml、windows.xml
  visio/windows.xml
  visio/pages/pages.xml                Pages/Page（PageSheet 页面尺寸 + Rel r:id）
  visio/pages/_rels/pages.xml.rels     → page1.xml、page2.xml ...
  visio/pages/pageN.xml                PageContents：Shapes + Connects

不使用 master：每个形状自带 Geometry Section（矩形 / 椭圆 / 直线），因此无需模具也可见。
节点为二维形状（Type="Shape"，Cell PinX/PinY/Width/Height/LocPinX/LocPinY + Text + Property 形状数据），
连线为一维形状（BeginX/BeginY/EndX/EndY，线段两端裁剪到节点边界），并在 Connects 里用
Connect FromCell="BeginX"/"EndX" → ToCell="PinX" 粘附到两个节点。

坐标：输入沿用 fmtkit.drawio 的图描述（像素，左上原点），按 96 像素 = 1 英寸换算，并翻转 y 轴
（Visio 原点在左下）。单位均为英寸（Visio 内部单位）。
"""
from __future__ import annotations

import datetime as _dt
import math
from typing import Optional, Sequence

from .common import Artifact, DEFAULT_DT, TEST_MARKER_LINE, XML_DECL, save, xml_attr, xml_escape
from .drawio import normalize_diagram
from .ooxml._opc import Package, app_xml, core_xml

__all__ = ["make_vsdx"]

NS_V = "http://schemas.microsoft.com/office/visio/2012/main"
NS_R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
RT_V_DOC = "http://schemas.microsoft.com/visio/2010/relationships/document"
RT_V_PAGES = "http://schemas.microsoft.com/visio/2010/relationships/pages"
RT_V_PAGE = "http://schemas.microsoft.com/visio/2010/relationships/page"
RT_V_WINDOWS = "http://schemas.microsoft.com/visio/2010/relationships/windows"
CT_V_DOC = "application/vnd.ms-visio.drawing.main+xml"
CT_V_PAGES = "application/vnd.ms-visio.pages+xml"
CT_V_PAGE = "application/vnd.ms-visio.page+xml"
CT_V_WINDOWS = "application/vnd.ms-visio.windows+xml"

PX = 96.0


def _f(v: float) -> str:
    v = float(v)
    if abs(v) < 1e-12:
        return "0"
    s = ("%.10f" % v).rstrip("0").rstrip(".")
    return s


def _color(c: Optional[str], default: str) -> str:
    c = (c or default).strip()
    if not c.startswith("#") or len(c) != 7:
        raise ValueError("颜色须为 #RRGGBB：%r" % c)
    return c.upper()


def _cell(n: str, v, f: Optional[str] = None, u: Optional[str] = None) -> str:
    a = '<Cell N="%s" V="%s"' % (n, xml_attr(v if isinstance(v, str) else _f(v)))
    if u:
        a += ' U="%s"' % u
    if f:
        a += ' F="%s"' % xml_attr(f)
    return a + "/>"


_DOCUMENT_XML = (
    XML_DECL +
    '<VisioDocument xmlns="%s" xmlns:r="%s" xml:space="preserve">' % (NS_V, NS_R) +
    '<DocumentSettings TopPage="0" DefaultTextStyle="0" DefaultLineStyle="0" DefaultFillStyle="0" '
    'DefaultGuideStyle="0"><GlueSettings>9</GlueSettings><SnapSettings>65847</SnapSettings>'
    '<SnapExtensions>34</SnapExtensions><SnapAngles/><DynamicGridEnabled>1</DynamicGridEnabled>'
    '<ProtectStyles>0</ProtectStyles><ProtectShapes>0</ProtectShapes><ProtectMasters>0</ProtectMasters>'
    '<ProtectBkgnds>0</ProtectBkgnds></DocumentSettings>'
    '<Colors><ColorEntry IX="0" RGB="#000000"/><ColorEntry IX="1" RGB="#FFFFFF"/>'
    '<ColorEntry IX="2" RGB="#FF0000"/><ColorEntry IX="3" RGB="#00FF00"/><ColorEntry IX="4" RGB="#0000FF"/>'
    '<ColorEntry IX="5" RGB="#FFFF00"/><ColorEntry IX="6" RGB="#FF00FF"/><ColorEntry IX="7" RGB="#00FFFF"/>'
    '</Colors>'
    '<FaceNames><FaceName NameU="Calibri" UnicodeRanges="-536859905 -1073732485 9 0" CharSets="536871423 0" '
    'Panose="2 15 5 2 2 2 4 3 2 4" Flags="325"/>'
    '<FaceName NameU="宋体" UnicodeRanges="3 680460288 6 0" CharSets="262145 0" '
    'Panose="2 1 6 0 3 1 1 1 1 1" Flags="357"/></FaceNames>'
    '<StyleSheets><StyleSheet ID="0" NameU="No Style" IsCustomNameU="1" Name="No Style" IsCustomName="1">'
    + "".join([
        _cell("EnableLineProps", "1"), _cell("EnableFillProps", "1"), _cell("EnableTextProps", "1"),
        _cell("HideForApply", "0"), _cell("LineWeight", 0.01041666666666667), _cell("LineColor", "0"),
        _cell("LinePattern", "1"), _cell("Rounding", "0"), _cell("EndArrowSize", "2"), _cell("BeginArrow", "0"),
        _cell("EndArrow", "0"), _cell("LineCap", "0"), _cell("BeginArrowSize", "2"), _cell("LineColorTrans", "0"),
        _cell("CompoundType", "0"), _cell("FillForegnd", "1"), _cell("FillBkgnd", "0"), _cell("FillPattern", "1"),
        _cell("ShdwForegnd", "0"), _cell("ShdwPattern", "0"), _cell("FillForegndTrans", "0"),
        _cell("FillBkgndTrans", "0"), _cell("ShdwForegndTrans", "0"), _cell("ShapeShdwType", "0"),
        _cell("ShapeShdwOffsetX", "0"), _cell("ShapeShdwOffsetY", "0"), _cell("ShapeShdwObliqueAngle", "0"),
        _cell("ShapeShdwScaleFactor", "1"), _cell("LeftMargin", 0.05555555555555555),
        _cell("RightMargin", 0.05555555555555555), _cell("TopMargin", 0.05555555555555555),
        _cell("BottomMargin", 0.05555555555555555), _cell("VerticalAlign", "1"), _cell("TextBkgnd", "0"),
        _cell("DefaultTabStop", 0.5), _cell("TextDirection", "0"), _cell("TextBkgndTrans", "0"),
        _cell("LockTextEdit", "0"), _cell("LockVtxEdit", "0"), _cell("NoAlignBox", "0"),
        _cell("ObjType", "0"), _cell("NoObjHandles", "0"), _cell("NonPrinting", "0"),
    ]) +
    '<Section N="Character"><Row IX="0">' + "".join([
        _cell("Font", "Calibri"), _cell("Color", "0"), _cell("Style", "0"), _cell("Case", "0"), _cell("Pos", "0"),
        _cell("FontScale", "1"), _cell("Size", 0.1666666666666667), _cell("DblUnderline", "0"),
        _cell("Overline", "0"), _cell("Strikethru", "0"), _cell("Letterspace", "0"), _cell("ColorTrans", "0"),
        _cell("AsianFont", "宋体"), _cell("LangID", "zh-CN"),
    ]) + '</Row></Section>'
    '<Section N="Paragraph"><Row IX="0">' + "".join([
        _cell("IndFirst", "0"), _cell("IndLeft", "0"), _cell("IndRight", "0"), _cell("SpLine", "-1.2"),
        _cell("SpBefore", "0"), _cell("SpAfter", "0"), _cell("HorzAlign", "1"), _cell("Bullet", "0"),
        _cell("BulletStr", ""), _cell("TextPosAfterBullet", "0"), _cell("Flags", "0"),
    ]) + '</Row></Section>'
    '</StyleSheet></StyleSheets>'
    '<DocumentSheet NameU="TheDoc" IsCustomNameU="1" Name="TheDoc" IsCustomName="1" LineStyle="0" '
    'FillStyle="0" TextStyle="0">' + _cell("OutputFormat", "0") + _cell("LockPreview", "0") +
    _cell("AddMarkup", "0") + _cell("ViewMarkup", "0") + _cell("DocLockReplace", "0") +
    _cell("NoCoauth", "0") + _cell("DocLockDuplicatePage", "0") + _cell("PreviewQuality", "0") +
    _cell("PreviewScope", "0") + _cell("DocLangID", "zh-CN") + '</DocumentSheet>'
    '</VisioDocument>')


def _windows_xml(page_w: float, page_h: float) -> str:
    return (XML_DECL + '<Windows ClientWidth="1280" ClientHeight="800" xmlns="%s" xmlns:r="%s" xml:space="preserve">'
            % (NS_V, NS_R) +
            '<Window ID="0" WindowType="Drawing" WindowState="1073741824" WindowLeft="-8" WindowTop="-31" '
            'WindowWidth="1296" WindowHeight="838" ContainerType="Page" Page="0" ViewScale="-1" '
            'ViewCenterX="%s" ViewCenterY="%s"><ShowRulers>1</ShowRulers><ShowGrid>1</ShowGrid>'
            '<ShowPageBreaks>0</ShowPageBreaks><ShowGuides>1</ShowGuides><ShowConnectionPoints>1</ShowConnectionPoints>'
            '<GlueSettings>9</GlueSettings><SnapSettings>65847</SnapSettings><SnapExtensions>34</SnapExtensions>'
            '<SnapAngles/><DynamicGridEnabled>1</DynamicGridEnabled><TabSplitterPos>0.5</TabSplitterPos></Window>'
            '</Windows>' % (_f(page_w / 2), _f(page_h / 2)))


def _geometry(shape: str, w: float, h: float, no_fill: bool, no_line: bool) -> str:
    head = ('<Section N="Geometry" IX="0">' + _cell("NoFill", "1" if no_fill else "0") +
            _cell("NoLine", "1" if no_line else "0") + _cell("NoShow", "0") + _cell("NoSnap", "0") +
            _cell("NoQuickDrag", "0"))
    if shape == "ellipse":
        rows = ('<Row T="Ellipse" IX="1">' + _cell("X", w / 2, "Width*0.5") + _cell("Y", h / 2, "Height*0.5") +
                _cell("A", w, "Width*1") + _cell("B", h / 2, "Height*0.5") + _cell("C", w / 2, "Width*0.5") +
                _cell("D", h, "Height*1") + "</Row>")
    else:
        pts = [(0, 0, "Width*0", "Height*0"), (w, 0, "Width*1", "Height*0"), (w, h, "Width*1", "Height*1"),
               (0, h, "Width*0", "Height*1"), (0, 0, "Geometry1.X1", "Geometry1.Y1")]
        rows = ""
        for i, (x, y, fx, fy) in enumerate(pts):
            t = "MoveTo" if i == 0 else "LineTo"
            rows += '<Row T="%s" IX="%d">' % (t, i + 1) + _cell("X", x, fx) + _cell("Y", y, fy) + "</Row>"
    return head + rows + "</Section>"


def _clip(cx: float, cy: float, hw: float, hh: float, tx: float, ty: float, ellipse: bool) -> tuple:
    """从节点中心 (cx,cy) 指向 (tx,ty) 的射线与节点边界的交点。"""
    dx, dy = tx - cx, ty - cy
    if abs(dx) < 1e-12 and abs(dy) < 1e-12:
        return cx, cy
    if ellipse:
        t = 1.0 / math.sqrt((dx / hw) ** 2 + (dy / hh) ** 2)
    else:
        tx_ = hw / abs(dx) if abs(dx) > 1e-12 else float("inf")
        ty_ = hh / abs(dy) if abs(dy) > 1e-12 else float("inf")
        t = min(tx_, ty_)
    t = min(t, 1.0)
    return cx + dx * t, cy + dy * t


def _props_section(props: dict, texts) -> str:
    if not props:
        return ""
    rows = []
    for i, (k, v) in enumerate(props.items()):
        k = str(k)
        rn = k if (k.isascii() and k[:1].isalpha() and all(c.isalnum() or c == "_" for c in k)) else "Row_%d" % (i + 1)
        rows.append('<Row N="%s">' % xml_attr(rn) + _cell("Value", str(v), u="STR") + _cell("Prompt", "") +
                    _cell("Label", k) + _cell("Format", "") + _cell("SortKey", "") + _cell("Type", "0") +
                    _cell("Invisible", "0") + _cell("Verify", "0") + _cell("DataLinked", "0") +
                    _cell("LangID", "zh-CN") + _cell("Calendar", "0") + "</Row>")
        texts.add(k)
        texts.add(v)
    return '<Section N="Property">%s</Section>' % "".join(rows)


def _char_section(size_pt: float, bold: bool = False) -> str:
    return ('<Section N="Character"><Row IX="0">' + _cell("Size", size_pt / 72.0, u="PT") +
            _cell("Style", "1" if bold else "0") + _cell("Color", "#000000") + _cell("LangID", "zh-CN") +
            "</Row></Section>")


class _Texts(list):
    def add(self, s) -> None:
        if s is None:
            return
        s = str(s)
        if s.strip() and s not in self:
            self.append(s)


def _page_contents(nodes, edges, page_h_in: float, texts) -> tuple:
    out = [XML_DECL, '<PageContents xmlns="%s" xmlns:r="%s" xml:space="preserve"><Shapes>' % (NS_V, NS_R)]
    sid = 0
    node_sid = {}
    node_geom = {}
    shapes = []
    for n in nodes:
        sid += 1
        node_sid[n["id"]] = sid
        w, h = n["w"] / PX, n["h"] / PX
        pinx = (n["x"] + n["w"] / 2) / PX
        piny = page_h_in - (n["y"] + n["h"] / 2) / PX
        node_geom[n["id"]] = (pinx, piny, w / 2, h / 2, n["shape"] == "ellipse")
        shape = n["shape"]
        fill = _color(n.get("fill"), "#DAE8FC" if shape not in ("zone", "text") else "#FFFFFF")
        stroke = _color(n.get("stroke"), "#000000")
        no_fill = shape in ("zone", "text")
        no_line = shape == "text"
        cells = [_cell("PinX", pinx), _cell("PinY", piny), _cell("Width", w), _cell("Height", h),
                 _cell("LocPinX", w / 2, "Width*0.5"), _cell("LocPinY", h / 2, "Height*0.5"),
                 _cell("Angle", "0"), _cell("FlipX", "0"), _cell("FlipY", "0"), _cell("ResizeMode", "0"),
                 _cell("LineWeight", 1.0 / 72.0, u="PT"), _cell("LineColor", stroke),
                 _cell("LinePattern", "2" if shape == "zone" else "1"),
                 _cell("FillForegnd", fill), _cell("FillPattern", "0" if no_fill else "1"),
                 _cell("VerticalAlign", "0" if shape == "zone" else "1")]
        if shape in ("zone", "text"):
            cells.append(_cell("ObjType", "4"))
        name = n["label"].split("\n")[0] if n["label"] else n["id"]
        lines = n["label"].split("\n") if n["label"] else []
        for line in lines:
            texts.add(line)
        body = ("".join(cells) + _char_section(10) + _props_section(n["props"], texts) +
                _geometry("ellipse" if shape == "ellipse" else "rect", w, h, no_fill, no_line))
        if shape in ("zone", "text"):
            body += ('<Section N="Paragraph"><Row IX="0">' + _cell("HorzAlign", "0") + "</Row></Section>")
        if lines:
            body += "<Text>%s</Text>" % xml_escape("\n".join(lines))
        shapes.append('<Shape ID="%d" NameU="%s" Name="%s" Type="Shape" LineStyle="0" FillStyle="0" TextStyle="0">%s'
                      '</Shape>' % (sid, xml_attr(n["id"]), xml_attr(name), body))
    connects = []
    for e in edges:
        sid += 1
        ax, ay, ahw, ahh, ael = node_geom[e["source"]]
        bx, by, bhw, bhh, bel = node_geom[e["target"]]
        x1, y1 = _clip(ax, ay, ahw, ahh, bx, by, ael)
        x2, y2 = _clip(bx, by, bhw, bhh, ax, ay, bel)
        length = math.hypot(x2 - x1, y2 - y1)
        ang = math.atan2(y2 - y1, x2 - x1)
        cells = [_cell("PinX", (x1 + x2) / 2, "(BeginX+EndX)/2"), _cell("PinY", (y1 + y2) / 2, "(BeginY+EndY)/2"),
                 _cell("Width", length, "SQRT((EndX-BeginX)^2+(EndY-BeginY)^2)"), _cell("Height", "0"),
                 _cell("LocPinX", length / 2, "Width*0.5"), _cell("LocPinY", "0", "Height*0.5"),
                 _cell("Angle", ang, "ATAN2(EndY-BeginY,EndX-BeginX)"), _cell("FlipX", "0"), _cell("FlipY", "0"),
                 _cell("BeginX", x1), _cell("BeginY", y1), _cell("EndX", x2), _cell("EndY", y2),
                 _cell("ObjType", "2"), _cell("LineWeight", 1.0 / 72.0, u="PT"), _cell("LineColor", "#000000"),
                 _cell("LinePattern", "2" if e.get("dashed") else "1"), _cell("BeginArrow", "0"),
                 _cell("EndArrow", "4" if e.get("arrow") else "0"), _cell("TextBkgnd", "#FFFFFF")]
        geom = ('<Section N="Geometry" IX="0">' + _cell("NoFill", "1") + _cell("NoLine", "0") + _cell("NoShow", "0") +
                _cell("NoSnap", "0") + _cell("NoQuickDrag", "0") +
                '<Row T="MoveTo" IX="1">' + _cell("X", "0", "Width*0") + _cell("Y", "0", "Height*0") + "</Row>"
                '<Row T="LineTo" IX="2">' + _cell("X", length, "Width*1") + _cell("Y", "0", "Height*0") + "</Row>"
                "</Section>")
        body = "".join(cells) + _char_section(9) + _props_section(e["props"], texts) + geom
        if e["label"]:
            for line in e["label"].split("\n"):
                texts.add(line)
            body += "<Text>%s</Text>" % xml_escape(e["label"])
        shapes.append('<Shape ID="%d" NameU="Connector.%d" Name="%s" Type="Shape" LineStyle="0" FillStyle="0" '
                      'TextStyle="0">%s</Shape>' % (sid, sid, xml_attr(e["label"].split("\n")[0] or "连接线"), body))
        connects.append('<Connect FromSheet="%d" FromCell="BeginX" FromPart="9" ToSheet="%d" ToCell="PinX" ToPart="3"/>'
                        % (sid, node_sid[e["source"]]))
        connects.append('<Connect FromSheet="%d" FromCell="EndX" FromPart="12" ToSheet="%d" ToCell="PinX" ToPart="3"/>'
                        % (sid, node_sid[e["target"]]))
    out.append("".join(shapes))
    out.append("</Shapes>")
    if connects:
        out.append("<Connects>%s</Connects>" % "".join(connects))
    out.append("</PageContents>")
    return "".join(out), sid


def make_vsdx(nodes: Optional[Sequence[dict]] = None, edges: Sequence[dict] = (), *,
              pages: Optional[Sequence[dict]] = None, name: str = "页-1", title: str = "", subject: str = "",
              author: str = "", last_modified_by: str = "", company: str = "", manager: str = "",
              keywords: str = "", description: str = "", created: Optional[_dt.datetime] = None,
              modified: Optional[_dt.datetime] = None, marker: bool = True, path=None) -> Artifact:
    """生成 Visio 2013+ 绘图（.vsdx）。

    参数：
      nodes / edges  单页图的节点与连线，格式同 fmtkit.drawio（像素坐标，左上原点；省略坐标时自动网格排布）。
                     节点 shape 支持 rect / rounded（按矩形画）/ ellipse / zone（虚线框、无填充）/ text（无边框）；
                     节点 props 写成形状数据（Section Property，Label=属性名、Value=值）。
                     连线 arrow=True 时 EndArrow=4，dashed=True 时虚线。
      pages          多页：[{"name": 页名, "nodes": [...], "edges": [...]}, ...]；与 nodes 二选一
      name           单页时的页名
      title/subject/author/last_modified_by/keywords/description/created/modified
                     docProps/core.xml（dc:title、dc:subject、dc:creator、cp:lastModifiedBy、cp:keywords、
                     dc:description、dcterms:created/modified；默认 DEFAULT_DT）
      company/manager  docProps/app.xml 的 Company / Manager
      marker         True 时第一页加一个写有测试标记的文本形状，并写进 dc:description
      path           给出时同时写盘

    返回：Artifact(ext="vsdx")，texts 含所有形状文字（按行）、形状数据的名称与值、页名和文档属性；
          meta["pages"] 含每页名称、尺寸（英寸）、形状数。
    """
    if (nodes is None) == (pages is None):
        raise ValueError("nodes 与 pages 必须且只能给一个")
    if pages is None:
        pages = [{"name": name, "nodes": nodes, "edges": edges}]
    created = created or DEFAULT_DT
    texts = _Texts()
    pkg = Package(created)
    pkg.ct.override("/visio/document.xml", CT_V_DOC)
    pkg.root_rels.add(RT_V_DOC, "visio/document.xml")
    desc = description
    if marker and TEST_MARKER_LINE not in (desc or ""):
        desc = (desc + " " if desc else "") + TEST_MARKER_LINE
    pkg.add_core_app(core_xml(title=title, subject=subject, creator=author, keywords=keywords, description=desc,
                              last_modified_by=last_modified_by or author, created=created,
                              modified=modified or created),
                     app_xml(application="Microsoft Visio", company=company, manager=manager, app_version="15.0000"))
    for s in (title, subject, author, last_modified_by, keywords, desc, company, manager):
        texts.add(s)
    pages_xml = [XML_DECL, '<Pages xmlns="%s" xmlns:r="%s" xml:space="preserve">' % (NS_V, NS_R)]
    prels = pkg.rels_for("visio/pages/pages.xml")
    meta_pages = []
    page_parts = []
    first_w = first_h = None
    for pi, pg in enumerate(pages):
        ns, es = normalize_diagram(pg.get("nodes") or [], pg.get("edges") or [])
        if marker and pi == 0:
            maxy = max([n["y"] + n["h"] for n in ns] + [40])
            ns.append({"id": "test-sample-marker", "label": TEST_MARKER_LINE, "shape": "text", "x": 40.0,
                       "y": maxy + 30, "w": 420.0, "h": 30.0, "props": {}})
        maxx = max([n["x"] + n["w"] for n in ns] + [0])
        maxy = max([n["y"] + n["h"] for n in ns] + [0])
        pw = max(11.69291338582677, (maxx + 40) / PX)
        ph = max(8.26771653543307, (maxy + 40) / PX)
        if first_w is None:
            first_w, first_h = pw, ph
        pname = str(pg.get("name") or "页-%d" % (pi + 1))
        texts.add(pname)
        xml, nshapes = _page_contents(ns, es, ph, texts)
        part = "page%d.xml" % (pi + 1)
        rid = prels.add(RT_V_PAGE, part)
        page_parts.append(("visio/pages/" + part, xml))
        pages_xml.append(
            '<Page ID="%d" NameU="Page-%d" Name="%s" ViewScale="-1" ViewCenterX="%s" ViewCenterY="%s">'
            '<PageSheet LineStyle="0" FillStyle="0" TextStyle="0">%s</PageSheet><Rel r:id="%s"/></Page>'
            % (pi, pi + 1, xml_attr(pname), _f(pw / 2), _f(ph / 2), "".join([
                _cell("PageWidth", pw), _cell("PageHeight", ph), _cell("ShdwOffsetX", 0.125),
                _cell("ShdwOffsetY", -0.125), _cell("PageScale", "1", u="IN"), _cell("DrawingScale", "1", u="IN"),
                _cell("DrawingSizeType", "0"), _cell("DrawingScaleType", "0"), _cell("InhibitSnap", "0"),
                _cell("PageLockReplace", "0"), _cell("PageLockDuplicate", "0"), _cell("UIVisibility", "0"),
                _cell("ShdwType", "0"), _cell("ShdwObliqueAngle", "0"), _cell("ShdwScaleFactor", "1"),
                _cell("DrawingResizeType", "1"), _cell("PageShapeSplit", "1"),
                _cell("PrintPageOrientation", "2" if pw >= ph else "1")]), rid))
        meta_pages.append({"name": pname, "width_in": pw, "height_in": ph, "shapes": nshapes,
                           "nodes": len(ns), "edges": len(es)})
    pages_xml.append("</Pages>")
    pkg.add_part("visio/document.xml", _DOCUMENT_XML)
    drels = pkg.rels_for("visio/document.xml")
    drels.add(RT_V_PAGES, "pages/pages.xml")
    drels.add(RT_V_WINDOWS, "windows.xml")
    pkg.add_part("visio/pages/pages.xml", "".join(pages_xml), CT_V_PAGES)
    for part, xml in page_parts:
        pkg.add_part(part, xml, CT_V_PAGE)
    pkg.add_part("visio/windows.xml", _windows_xml(first_w, first_h), CT_V_WINDOWS)
    art = Artifact(data=pkg.to_bytes(), texts=list(texts), ext="vsdx", meta={"pages": meta_pages})
    save(art, path)
    return art
