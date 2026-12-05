"""OPC（ECMA-376 Part 2）包构建公共部件：[Content_Types].xml、关系、core/app 属性。

docx / xlsx / pptx 三个写入器共用。
"""
from __future__ import annotations

import datetime as _dt
from typing import Optional

from ..common import XML_DECL, ZipBuilder, w3cdtf, xml_attr, xml_escape

NS_CT = "http://schemas.openxmlformats.org/package/2006/content-types"
NS_REL = "http://schemas.openxmlformats.org/package/2006/relationships"
R_OFFICE = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
R_PKG = "http://schemas.openxmlformats.org/package/2006/relationships"

RT_OFFICE_DOC = R_OFFICE + "/officeDocument"
RT_CORE = R_PKG + "/metadata/core-properties"
RT_APP = R_OFFICE + "/extended-properties"
RT_CUSTOM = R_OFFICE + "/custom-properties"
RT_STYLES = R_OFFICE + "/styles"
RT_THEME = R_OFFICE + "/theme"
RT_IMAGE = R_OFFICE + "/image"
RT_HYPERLINK = R_OFFICE + "/hyperlink"
RT_COMMENTS = R_OFFICE + "/comments"
RT_VBA = "http://schemas.microsoft.com/office/2006/relationships/vbaProject"

CT_CORE = "application/vnd.openxmlformats-package.core-properties+xml"
CT_APP = "application/vnd.openxmlformats-officedocument.extended-properties+xml"
CT_RELS = "application/vnd.openxmlformats-package.relationships+xml"
CT_VBA = "application/vnd.ms-office.vbaProject"
CT_THEME = "application/vnd.openxmlformats-officedocument.theme+xml"

IMAGE_CT = {"png": "image/png", "jpeg": "image/jpeg", "jpg": "image/jpeg", "gif": "image/gif",
            "bmp": "image/bmp", "tiff": "image/tiff", "tif": "image/tiff", "emf": "image/x-emf",
            "wmf": "image/x-wmf", "vml": "application/vnd.openxmlformats-officedocument.vmlDrawing",
            "bin": "application/vnd.openxmlformats-officedocument.oleObject"}


def sniff_image_ext(data: bytes) -> str:
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        return "png"
    if data[:3] == b"\xff\xd8\xff":
        return "jpeg"
    if data[:6] in (b"GIF87a", b"GIF89a"):
        return "gif"
    if data[:2] == b"BM":
        return "bmp"
    if data[:4] in (b"II*\x00", b"MM\x00*"):
        return "tiff"
    raise ValueError("unknown image type")


def image_size(data: bytes) -> tuple:
    """返回 (宽, 高) 像素；用于计算 EMU 尺寸。"""
    import struct
    ext = sniff_image_ext(data)
    if ext == "png":
        return struct.unpack(">II", data[16:24])
    if ext == "gif":
        return struct.unpack("<HH", data[6:10])
    if ext == "bmp":
        w, h = struct.unpack("<ii", data[18:26])
        return w, abs(h)
    if ext == "jpeg":
        i = 2
        while i < len(data):
            if data[i] != 0xFF:
                i += 1
                continue
            m = data[i + 1]
            if m in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
                h, w = struct.unpack(">HH", data[i + 5:i + 9])
                return w, h
            if m in (0xD8, 0x01) or 0xD0 <= m <= 0xD7:
                i += 2
                continue
            ln = struct.unpack(">H", data[i + 2:i + 4])[0]
            i += 2 + ln
    if ext == "tiff":
        return 100, 100
    return 100, 100


class Rels:
    """一个 .rels 部件。add() 返回 rId。"""

    def __init__(self):
        self.items: list = []

    def add(self, rtype: str, target: str, external: bool = False, rid: Optional[str] = None) -> str:
        rid = rid or "rId%d" % (len(self.items) + 1)
        self.items.append((rid, rtype, target, external))
        return rid

    def xml(self) -> str:
        out = [XML_DECL, '<Relationships xmlns="%s">' % NS_REL]
        for rid, rtype, target, ext in self.items:
            out.append('<Relationship Id="%s" Type="%s" Target="%s"%s/>' % (
                rid, rtype, xml_attr(target), ' TargetMode="External"' if ext else ""))
        out.append("</Relationships>")
        return "".join(out)

    def __len__(self):
        return len(self.items)


class ContentTypes:
    def __init__(self):
        self.defaults = {"rels": CT_RELS, "xml": "application/xml"}
        self.overrides: dict = {}

    def default(self, ext: str, ct: str):
        self.defaults[ext.lower()] = ct

    def override(self, partname: str, ct: str):
        if not partname.startswith("/"):
            partname = "/" + partname
        self.overrides[partname] = ct

    def xml(self) -> str:
        out = [XML_DECL, '<Types xmlns="%s">' % NS_CT]
        for ext, ct in self.defaults.items():
            out.append('<Default Extension="%s" ContentType="%s"/>' % (ext, ct))
        for pn, ct in self.overrides.items():
            out.append('<Override PartName="%s" ContentType="%s"/>' % (xml_attr(pn), ct))
        out.append("</Types>")
        return "".join(out)


def core_xml(title: str = "", subject: str = "", creator: str = "", keywords: str = "",
             description: str = "", last_modified_by: str = "", revision: int = 1,
             created: Optional[_dt.datetime] = None, modified: Optional[_dt.datetime] = None,
             category: str = "", content_status: str = "") -> str:
    e = xml_escape
    parts = [XML_DECL,
             '<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" '
             'xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" '
             'xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">']
    if title:
        parts.append("<dc:title>%s</dc:title>" % e(title))
    if subject:
        parts.append("<dc:subject>%s</dc:subject>" % e(subject))
    parts.append("<dc:creator>%s</dc:creator>" % e(creator))
    if keywords:
        parts.append("<cp:keywords>%s</cp:keywords>" % e(keywords))
    if description:
        parts.append("<dc:description>%s</dc:description>" % e(description))
    parts.append("<cp:lastModifiedBy>%s</cp:lastModifiedBy>" % e(last_modified_by or creator))
    parts.append("<cp:revision>%d</cp:revision>" % revision)
    if category:
        parts.append("<cp:category>%s</cp:category>" % e(category))
    if content_status:
        parts.append("<cp:contentStatus>%s</cp:contentStatus>" % e(content_status))
    parts.append('<dcterms:created xsi:type="dcterms:W3CDTF">%s</dcterms:created>' % w3cdtf(created))
    parts.append('<dcterms:modified xsi:type="dcterms:W3CDTF">%s</dcterms:modified>' % w3cdtf(modified or created))
    parts.append("</cp:coreProperties>")
    return "".join(parts)


def app_xml(application: str = "Microsoft Office Word", company: str = "", manager: str = "",
            app_version: str = "16.0000", extra_xml: str = "") -> str:
    e = xml_escape
    parts = [XML_DECL,
             '<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" '
             'xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">',
             "<Application>%s</Application>" % e(application), "<DocSecurity>0</DocSecurity>",
             "<ScaleCrop>false</ScaleCrop>", extra_xml]
    if manager:
        parts.append("<Manager>%s</Manager>" % e(manager))
    if company:
        parts.append("<Company>%s</Company>" % e(company))
    parts += ["<LinksUpToDate>false</LinksUpToDate>", "<SharedDoc>false</SharedDoc>",
              "<HyperlinksChanged>false</HyperlinksChanged>", "<AppVersion>%s</AppVersion>" % app_version,
              "</Properties>"]
    return "".join(parts)


class Package:
    """OPC 包：parts 按添加顺序写出（[Content_Types].xml 永远第一个）。"""

    def __init__(self, dt: Optional[_dt.datetime] = None):
        self.dt = dt
        self.ct = ContentTypes()
        self.root_rels = Rels()
        self.parts: dict = {}       # name -> bytes
        self.part_rels: dict = {}   # part name -> Rels

    def add_part(self, name: str, data, content_type: Optional[str] = None):
        name = name.lstrip("/")
        if isinstance(data, str):
            data = data.encode("utf-8")
        self.parts[name] = data
        if content_type:
            self.ct.override("/" + name, content_type)

    def rels_for(self, part: str) -> Rels:
        part = part.lstrip("/")
        if part not in self.part_rels:
            self.part_rels[part] = Rels()
        return self.part_rels[part]

    def add_core_app(self, core: str, app: str):
        self.add_part("docProps/core.xml", core, CT_CORE)
        self.add_part("docProps/app.xml", app, CT_APP)
        self.root_rels.add(RT_CORE, "docProps/core.xml")
        self.root_rels.add(RT_APP, "docProps/app.xml")

    def to_bytes(self) -> bytes:
        zb = ZipBuilder(self.dt)
        zb.add("[Content_Types].xml", self.ct.xml())
        zb.add("_rels/.rels", self.root_rels.xml())
        for name, data in self.parts.items():
            zb.add(name, data)
        for part, rels in self.part_rels.items():
            if not len(rels):
                continue
            d, _, f = part.rpartition("/")
            relname = (d + "/" if d else "") + "_rels/" + f + ".rels"
            zb.add(relname, rels.xml())
        return zb.bytes()


def vba_project_bin(kind: str = "word", module_code: Optional[str] = None, **kwargs) -> tuple:
    """返回 (bytes, is_real_cfb)。优先用 fmtkit.vba 生成真正的 CFB 容器，缺失时回退占位。

    kwargs 原样透传给 fmtkit.vba.vba_project_bin（如 excel_sheets=[...]、module_name=）。
    """
    try:
        from .. import vba  # type: ignore
        return vba.vba_project_bin(host=kind, module_code=module_code, **kwargs), True
    except Exception:
        # 占位：CFB 魔数 + 说明，不是合法 CFB
        return b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" + b"FMTKIT-PLACEHOLDER-vbaProject.bin TEST SAMPLE - FICTIONAL DATA", False
