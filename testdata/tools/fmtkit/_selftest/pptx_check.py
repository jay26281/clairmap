"""pptx / pptm 独立验证脚本：python3 -m fmtkit._selftest.pptx_check [输出目录]

1. 自写读取器（zipfile + xml.etree，不复用 fmtkit.ooxml.pptx 的任何代码）：
   - 内容类型覆盖全部部件、Override 指向存在的部件、主部件内容类型正确（pptx / pptm）
   - 所有 .rels 的内部目标存在；所有 XML 里的 r:id / r:embed 都能在本部件 rels 里解析
   - 全部部件可从根关系到达（无孤立部件）
   - presentation.xml：sldMasterIdLst（id ≥ 2147483648）、sldIdLst（256 ≤ id < 2147483648）、sldSz、notesSz、
     defaultTextStyle、有备注时 notesMasterIdLst
   - 母版 sldLayoutIdLst id 范围与唯一性、母版→主题、版式→母版、版式名称与占位符类型
   - 每张幻灯片→版式；备注页↔幻灯片双向关系、备注页→备注母版→主题
   - 主题：clrScheme 12 色、fontScheme（含非空 ea）、fmtScheme 四组各 ≥3
   - 表格：每行 tc 数 = gridCol 数，gridSpan/hMerge、rowSpan/vMerge 一致
   - app.xml：Slides / Notes / HiddenSlides 计数、HeadingPairs 与 TitlesOfParts 一致
   - 抽取全部文字，核对 Artifact.texts 全部能在文件中找到
2. LibreOffice：pptx/pptm → pdf（pdftotext 核对中文标题、正文、表格），→ odp（核对 presentation:notes 与隐藏页）
3. 确定性：同参数两次生成字节一致
"""
from __future__ import annotations

import os
import posixpath
import random
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile

A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
P = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
PR = "{http://schemas.openxmlformats.org/package/2006/relationships}"
CTNS = "{http://schemas.openxmlformats.org/package/2006/content-types}"
EP = "{http://schemas.openxmlformats.org/officeDocument/2006/extended-properties}"
VT = "{http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes}"
RTB = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
PML = "application/vnd.openxmlformats-officedocument.presentationml."

SCRATCH = "/tmp/claude-0/-home-user/9d41a253-5120-552e-883a-71dc305eb2e7/scratchpad/pptx"


_FILL = "noFill|solidFill|gradFill|blipFill|pattFill|grpFill"
_PPR = ["lnSpc", "spcBef", "spcAft", "buClrTx|buClr", "buSzTx|buSzPct|buSzPts", "buFontTx|buFont",
        "buNone|buAutoNum|buChar|buBlip", "tabLst", "defRPr", "extLst"]
_RPR = ["ln", _FILL, "effectLst|effectDag", "highlight", "uLnTx|uLn", "uFillTx|uFill", "latin", "ea", "cs", "sym",
        "hlinkClick", "hlinkMouseOver", "rtl", "extLst"]
_SPPR = ["xfrm", "custGeom|prstGeom", _FILL, "ln", "effectLst|effectDag", "scene3d", "sp3d", "extLst"]
# ECMA-376 第 1 部分各复杂类型的子元素顺序（xsd:sequence），用于离线检查元素顺序
SEQ = {
    "p:presentation": ["sldMasterIdLst", "notesMasterIdLst", "handoutMasterIdLst", "sldIdLst", "sldSz", "notesSz",
                       "smartTags", "embeddedFontLst", "custShowLst", "photoAlbum", "custDataLst", "kinsoku",
                       "defaultTextStyle", "modifyVerifier", "extLst"],
    "p:sld": ["cSld", "clrMapOvr", "transition", "timing", "extLst"],
    "p:sldLayout": ["cSld", "clrMapOvr", "transition", "timing", "hf", "extLst"],
    "p:sldMaster": ["cSld", "clrMap", "sldLayoutIdLst", "transition", "timing", "hf", "txStyles", "extLst"],
    "p:notes": ["cSld", "clrMapOvr", "extLst"],
    "p:notesMaster": ["cSld", "clrMap", "hf", "notesStyle", "extLst"],
    "p:cSld": ["bg", "spTree", "custDataLst", "controls", "extLst"],
    "p:bg": ["bgPr|bgRef"],
    "p:spTree": ["nvGrpSpPr", "grpSpPr", "sp|grpSp|graphicFrame|cxnSp|pic|contentPart", "extLst"],
    "p:nvGrpSpPr": ["cNvPr", "cNvGrpSpPr", "nvPr"],
    "p:sp": ["nvSpPr", "spPr", "style", "txBody", "extLst"],
    "p:nvSpPr": ["cNvPr", "cNvSpPr", "nvPr"],
    "p:nvPr": ["ph", "audioCd|wavAudioFile|audioFile|videoFile|quickTimeFile", "custDataLst", "extLst"],
    "p:spPr": _SPPR, "p:grpSpPr": _SPPR,
    "p:txBody": ["bodyPr", "lstStyle", "p"], "a:txBody": ["bodyPr", "lstStyle", "p"],
    "a:p": ["pPr", "r|br|fld", "endParaRPr"],
    "a:pPr": _PPR, "a:defPPr": _PPR, **{"a:lvl%dpPr" % i: _PPR for i in range(1, 10)},
    "a:rPr": _RPR, "a:defRPr": _RPR, "a:endParaRPr": _RPR,
    "a:r": ["rPr", "t"], "a:fld": ["rPr", "pPr", "t"], "a:br": ["rPr"],
    "a:bodyPr": ["prstTxWarp", "noAutofit|normAutofit|spAutoFit", "scene3d", "sp3d", "flatTx", "extLst"],
    "a:lstStyle": ["defPPr"] + ["lvl%dpPr" % i for i in range(1, 10)] + ["extLst"],
    "p:pic": ["nvPicPr", "blipFill", "spPr", "style", "extLst"],
    "p:nvPicPr": ["cNvPr", "cNvPicPr", "nvPr"],
    "p:blipFill": ["blip", "srcRect", "tile|stretch"],
    "p:graphicFrame": ["nvGraphicFramePr", "xfrm", "graphic", "extLst"],
    "p:nvGraphicFramePr": ["cNvPr", "cNvGraphicFramePr", "nvPr"],
    "a:tbl": ["tblPr", "tblGrid", "tr"],
    "a:tblPr": [_FILL, "effectLst|effectDag", "tableStyle|tableStyleId", "extLst"],
    "a:tr": ["tc", "extLst"], "a:tc": ["txBody", "tcPr", "extLst"],
    "p:txStyles": ["titleStyle", "bodyStyle", "otherStyle", "extLst"],
    "a:theme": ["themeElements", "objectDefaults", "extraClrSchemeLst", "custClrLst", "extLst"],
    "a:themeElements": ["clrScheme", "fontScheme", "fmtScheme", "extLst"],
    "a:majorFont": ["latin", "ea", "cs", "font", "extLst"], "a:minorFont": ["latin", "ea", "cs", "font", "extLst"],
    "a:fmtScheme": ["fillStyleLst", "lnStyleLst", "effectStyleLst", "bgFillStyleLst"],
    "a:ln": ["noFill|solidFill|gradFill|pattFill", "prstDash|custDash", "round|bevel|miter", "headEnd", "tailEnd",
             "extLst"],
    "a:gradFill": ["gsLst", "lin|path", "tileRect"],
    "p:viewPr": ["normalViewPr", "slideViewPr", "outlineViewPr", "notesTextViewPr", "sorterViewPr", "notesViewPr",
                 "gridSpacing", "extLst"],
    "p:normalViewPr": ["restoredLeft", "restoredTop", "extLst"],
    "p:cSldViewPr": ["cViewPr", "guideLst", "extLst"],
    "p:cViewPr": ["scale", "origin"],
    "a:xfrm": ["off", "ext", "chOff", "chExt"], "p:xfrm": ["off", "ext"],
}
_PFX = {A: "a:", P: "p:"}


def _short(tag: str) -> str:
    for ns, px in _PFX.items():
        if tag.startswith(ns):
            return px + tag[len(ns):]
    return tag


def check_order(root, part: str, errs: list) -> None:
    """按 SEQ 检查每个已知元素的子元素顺序与是否有未知子元素。"""
    for el in root.iter():
        key = _short(el.tag)
        seq = SEQ.get(key)
        if not seq:
            continue
        groups = [set(g.split("|")) for g in seq]
        last = -1
        for ch in el:
            local = _short(ch.tag).split(":", 1)[-1]
            idx = next((i for i, g in enumerate(groups) if local in g), None)
            if idx is None:
                errs.append("%s: <%s> 下出现未知子元素 <%s>" % (part, key, _short(ch.tag)))
            elif idx < last:
                errs.append("%s: <%s> 子元素顺序错误（<%s> 出现在后序元素之后）" % (part, key, _short(ch.tag)))
            else:
                last = idx


class Reader:
    """独立的 pptx 读取 / 结构校验器。"""

    def __init__(self, data: bytes):
        import io
        self.z = zipfile.ZipFile(io.BytesIO(data))
        self.names = self.z.namelist()
        self.errors: list = []
        self.info: dict = {}
        self._xml: dict = {}

    def err(self, msg: str):
        self.errors.append(msg)

    def xml(self, name: str):
        if name not in self._xml:
            self._xml[name] = ET.fromstring(self.z.read(name))
        return self._xml[name]

    @staticmethod
    def rels_name(part: str) -> str:
        d, f = posixpath.split(part)
        return posixpath.join(d, "_rels", f + ".rels")

    def rels(self, part: str) -> dict:
        """rId -> (type, 目标部件名或外部 URL, external)"""
        rn = self.rels_name(part) if part else "_rels/.rels"
        out = {}
        if rn not in self.names:
            return out
        base = posixpath.dirname(part)
        for rel in self.xml(rn).findall(PR + "Relationship"):
            rid, typ, tgt = rel.get("Id"), rel.get("Type"), rel.get("Target")
            ext = rel.get("TargetMode") == "External"
            if not ext:
                tgt = tgt.lstrip("/") if tgt.startswith("/") else posixpath.normpath(posixpath.join(base, tgt))
            if rid in out:
                self.err("%s 重复的关系 Id %s" % (rn, rid))
            out[rid] = (typ, tgt, ext)
        return out

    def rel_of(self, part: str, rtype_suffix: str) -> list:
        return [t for (ty, t, e) in self.rels(part).values() if ty == RTB + rtype_suffix]

    # ------------------------------------------------------------------
    def check(self) -> dict:
        names = self.names
        # 1. 全部 XML 可解析
        for n in names:
            if n.endswith(".xml") or n.endswith(".rels"):
                try:
                    self.xml(n)
                except ET.ParseError as ex:
                    self.err("XML 不合法 %s: %s" % (n, ex))
        if self.errors:
            return self.info
        for n in names:
            if n.endswith(".xml") and n.startswith("ppt/"):
                check_order(self.xml(n), n, self.errors)
        # 2. 内容类型
        ct = self.xml("[Content_Types].xml")
        defaults = {d.get("Extension").lower(): d.get("ContentType") for d in ct.findall(CTNS + "Default")}
        overrides = {o.get("PartName").lstrip("/"): o.get("ContentType") for o in ct.findall(CTNS + "Override")}
        for pn in overrides:
            if pn not in names:
                self.err("Override 指向不存在的部件 %s" % pn)

        def ctype(n):
            if n in overrides:
                return overrides[n]
            return defaults.get(n.rsplit(".", 1)[-1].lower())

        for n in names:
            if n == "[Content_Types].xml":
                continue
            if ctype(n) is None:
                self.err("部件没有内容类型 %s" % n)
        self.ctype = ctype
        # 3. 关系与可达性
        rel_parts = [""] + [n for n in names if not n.endswith(".rels") and n != "[Content_Types].xml"]
        reach = set()
        stack = [""]
        while stack:
            p = stack.pop()
            for rid, (ty, tgt, ext) in self.rels(p).items():
                if ext:
                    continue
                if tgt not in names:
                    self.err("%s 的 %s 目标不存在：%s" % (p or "/", rid, tgt))
                    continue
                if tgt not in reach:
                    reach.add(tgt)
                    stack.append(tgt)
        for n in rel_parts[1:]:
            if n not in reach:
                self.err("孤立部件（根关系不可达）%s" % n)
        # r:id 引用
        for n in rel_parts[1:]:
            if not n.endswith(".xml"):
                continue
            rids = set(self.rels(n))
            for el in self.xml(n).iter():
                for k, v in el.attrib.items():
                    if k.startswith(R) and v not in rids:
                        self.err("%s 中 %s=%s 在 rels 里不存在" % (n, k, v))
        # 4. presentation
        offdoc = [t for (ty, t, e) in self.rels("").values() if ty == RTB + "officeDocument"]
        if len(offdoc) != 1:
            self.err("根关系 officeDocument 数量 %d" % len(offdoc))
            return self.info
        pres = offdoc[0]
        self.info["main_ct"] = ctype(pres)
        if ctype(pres) not in (PML + "presentation.main+xml",
                               "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml"):
            self.err("主部件内容类型错误 %s" % ctype(pres))
        px = self.xml(pres)
        prels = self.rels(pres)
        for tag in ("sldMasterIdLst", "sldSz", "notesSz", "defaultTextStyle"):
            if px.find(P + tag) is None:
                self.err("presentation.xml 缺少 %s" % tag)
        order = [c.tag.replace(P, "p:") for c in px]
        want = ["p:sldMasterIdLst", "p:notesMasterIdLst", "p:handoutMasterIdLst", "p:sldIdLst", "p:sldSz",
                "p:notesSz", "p:defaultTextStyle"]
        idx = [want.index(t) for t in order if t in want]
        if idx != sorted(idx):
            self.err("presentation.xml 子元素顺序错误 %s" % order)
        master_ids = []
        masters = []
        for m in px.findall(P + "sldMasterIdLst/" + P + "sldMasterId"):
            i = int(m.get("id"))
            master_ids.append(i)
            if i < 2147483648:
                self.err("sldMasterId id=%d < 2147483648" % i)
            typ, tgt, _ = prels[m.get(R + "id")]
            if typ != RTB + "slideMaster" or ctype(tgt) != PML + "slideMaster+xml":
                self.err("sldMasterId 指向的不是母版 %s" % tgt)
            masters.append(tgt)
        slides = []
        seen = set()
        for s in px.findall(P + "sldIdLst/" + P + "sldId"):
            i = int(s.get("id"))
            if not 256 <= i < 2147483648 or i in seen:
                self.err("sldId id=%d 越界或重复" % i)
            seen.add(i)
            typ, tgt, _ = prels[s.get(R + "id")]
            if typ != RTB + "slide" or ctype(tgt) != PML + "slide+xml":
                self.err("sldId 指向的不是幻灯片 %s" % tgt)
            slides.append(tgt)
        nm_list = px.findall(P + "notesMasterIdLst/" + P + "notesMasterId")
        pres_nm = [prels[n.get(R + "id")][1] for n in nm_list]
        if pres_nm and ctype(pres_nm[0]) != PML + "notesMaster+xml":
            self.err("notesMasterId 指向的不是备注母版")
        if not self.rel_of(pres, "presProps") or not self.rel_of(pres, "viewProps") \
                or not self.rel_of(pres, "tableStyles") or not self.rel_of(pres, "theme"):
            self.err("presentation 缺少 presProps/viewProps/tableStyles/theme 关系")
        vba = [t for (ty, t, e) in prels.values() if ty.endswith("/vbaProject")]
        self.info["vba"] = vba
        if self.info["main_ct"].startswith("application/vnd.ms-powerpoint") != bool(vba):
            self.err("宏内容类型与 vbaProject 关系不匹配")
        if vba and ctype(vba[0]) != "application/vnd.ms-office.vbaProject":
            self.err("vbaProject.bin 内容类型错误 %s" % ctype(vba[0]))
        if vba:
            vb = self.z.read(vba[0])
            if vb[:8] != b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1":
                self.err("vbaProject.bin 不是 CFB")
            # 粗查 CFB 目录项名（UTF-16LE）：真实工程应有 VBA 存储、dir 与 PROJECT 流
            self.info["vba_streams"] = [n for n in ("VBA", "dir", "PROJECT", "_VBA_PROJECT")
                                        if n.encode("utf-16-le") + b"\x00\x00" in vb]
        # 5. 母版、版式、主题
        layout_names = {}
        all_ids = set(master_ids)
        for m in masters:
            mx = self.xml(m)
            th = self.rel_of(m, "theme")
            if len(th) != 1:
                self.err("母版 %s 主题关系数 %d" % (m, len(th)))
            else:
                self.check_theme(th[0])
            mtypes = {ph.get("type", "body") for ph in mx.iter(P + "ph")}
            for t in ("title", "body"):
                if t not in mtypes:
                    self.err("母版缺少占位符 %s" % t)
            if mx.find(P + "clrMap") is None or mx.find(P + "txStyles") is None:
                self.err("母版缺少 clrMap / txStyles")
            mrels = self.rels(m)
            for li in mx.findall(P + "sldLayoutIdLst/" + P + "sldLayoutId"):
                i = int(li.get("id"))
                if i < 2147483648 or i in all_ids:
                    self.err("sldLayoutId id=%d 越界或与母版/其他版式重复" % i)
                all_ids.add(i)
                typ, lt, _ = mrels[li.get(R + "id")]
                if ctype(lt) != PML + "slideLayout+xml":
                    self.err("sldLayoutId 指向的不是版式")
                back = self.rel_of(lt, "slideMaster")
                if back != [m]:
                    self.err("版式 %s 未指回母版 %s" % (lt, back))
                lx = self.xml(lt)
                nm = lx.find(P + "cSld").get("name")
                phs = sorted({ph.get("type", "obj" if ph.get("idx") else "") + ("" if ph.get("type") else ":" + ph.get("idx", ""))
                              for ph in lx.iter(P + "ph")})
                layout_names[lt] = nm
                self.info.setdefault("layouts", {})[nm] = {"type": lx.get("type"), "ph": phs}
        names_set = set(layout_names.values())
        for need in ("Title Slide", "Title and Content"):
            if need not in names_set:
                self.err("缺少版式 %s" % need)
        lay = self.info.get("layouts", {})
        if "Title Slide" in lay and not {"ctrTitle", "subTitle"} <= set(lay["Title Slide"]["ph"]):
            self.err("Title Slide 版式缺少 ctrTitle/subTitle")
        if "Title and Content" in lay and not ("title" in lay["Title and Content"]["ph"]
                                               and "obj:1" in lay["Title and Content"]["ph"]):
            self.err("Title and Content 版式缺少 title / idx=1 占位符")
        # 6. 幻灯片
        out_slides = []
        n_notes = 0
        for num, sp in enumerate(slides, 1):
            sx = self.xml(sp)
            lts = self.rel_of(sp, "slideLayout")
            if len(lts) != 1 or lts[0] not in layout_names:
                self.err("幻灯片 %s 版式关系错误 %s" % (sp, lts))
            for el in sx.iter():
                if el.tag in (A + "rPr", A + "endParaRPr", A + "defRPr") and el.get("sz") is not None:
                    if not 100 <= int(el.get("sz")) <= 400000:
                        self.err("%s 字号 sz=%s 超出 ST_TextFontSize 100..400000" % (sp, el.get("sz")))
            ids = [int(c.get("id")) for c in sx.iter(P + "cNvPr")]
            if len(ids) != len(set(ids)):
                self.err("幻灯片 %s cNvPr id 重复" % sp)
            info = {"part": sp, "number": num, "hidden": sx.get("show") == "0",
                    "layout": layout_names.get(lts[0]) if lts else None,
                    "title": "", "texts": [], "notes": [], "tables": 0, "images": 0}
            for shp in sx.iter(P + "sp"):
                ph = shp.find(P + "nvSpPr/" + P + "nvPr/" + P + "ph")
                t = ["".join(x.text or "" for x in p_.iter(A + "t")) for p_ in shp.iter(A + "p")]
                if ph is not None and ph.get("type") in ("title", "ctrTitle"):
                    info["title"] = "\n".join(t)
            info["texts"] = [x.text for x in sx.iter(A + "t") if x.text]
            info["texts"] += [c.get("descr") for c in sx.iter(P + "cNvPr") if c.get("descr")]
            for tbl in sx.iter(A + "tbl"):
                info["tables"] += 1
                self.check_table(sp, tbl)
            srels = self.rels(sp)
            for blip in sx.iter(A + "blip"):
                typ, tgt, _ = srels[blip.get(R + "embed")]
                info["images"] += 1
                if typ != RTB + "image" or not (ctype(tgt) or "").startswith("image/"):
                    self.err("图片关系 / 内容类型错误 %s" % tgt)
                elif self.z.read(tgt)[:4] not in (b"\x89PNG", b"\xff\xd8\xff\xe0", b"\xff\xd8\xff\xe1", b"GIF8"):
                    if self.z.read(tgt)[:2] != b"BM":
                        self.err("图片字节魔数不符 %s" % tgt)
            notes = self.rel_of(sp, "notesSlide")
            if len(notes) > 1:
                self.err("幻灯片 %s 有多个备注页" % sp)
            if notes:
                n_notes += 1
                npart = notes[0]
                if ctype(npart) != PML + "notesSlide+xml":
                    self.err("备注页内容类型错误")
                if self.rel_of(npart, "slide") != [sp]:
                    self.err("备注页 %s 未指回幻灯片 %s" % (npart, sp))
                nm = self.rel_of(npart, "notesMaster")
                if len(nm) != 1 or nm != pres_nm:
                    self.err("备注页 %s 的备注母版 %s 与 presentation notesMasterIdLst %s 不一致" % (npart, nm, pres_nm))
                nx = self.xml(npart)
                for shp in nx.iter(P + "sp"):
                    ph = shp.find(P + "nvSpPr/" + P + "nvPr/" + P + "ph")
                    if ph is not None and ph.get("type") == "body":
                        info["notes"] += [x.text for x in shp.iter(A + "t") if x.text]
            out_slides.append(info)
        if n_notes and not pres_nm:
            self.err("有备注页但 presentation.xml 没有 notesMasterIdLst")
        for nm in pres_nm:
            th = self.rel_of(nm, "theme")
            if len(th) != 1:
                self.err("备注母版缺少主题")
            else:
                self.check_theme(th[0])
            if th and masters and th[0] in [self.rel_of(m, "theme")[0] for m in masters]:
                self.err("备注母版与幻灯片母版共用同一个主题部件（PowerPoint 不这样输出）")
        self.info["slides"] = out_slides
        # 7. 属性
        core = self.xml("docProps/core.xml")
        self.info["core"] = {el.tag.split("}")[1]: el.text or "" for el in core}
        app = self.xml("docProps/app.xml")

        def iv(tag):
            e = app.find(EP + tag)
            return int(e.text) if e is not None else None

        hidden = sum(1 for s in out_slides if s["hidden"])
        for tag, want_v in (("Slides", len(out_slides)), ("Notes", n_notes), ("HiddenSlides", hidden)):
            if iv(tag) != want_v:
                self.err("app.xml %s=%s，实际 %d" % (tag, iv(tag), want_v))
        hp = app.find(EP + "HeadingPairs/" + VT + "vector")
        tp = app.find(EP + "TitlesOfParts/" + VT + "vector")
        if hp is None or tp is None:
            self.err("app.xml 缺少 HeadingPairs / TitlesOfParts")
        else:
            variants = list(hp)
            if int(hp.get("size")) != len(variants) or int(tp.get("size")) != len(list(tp)):
                self.err("vector size 与子元素数不符")
            counts = [int(v.find(VT + "i4").text) for v in variants[1::2]]
            if sum(counts) != len(list(tp)):
                self.err("HeadingPairs 计数和 %d ≠ TitlesOfParts %d" % (sum(counts), len(list(tp))))
            labels = [v.find(VT + "lpstr").text for v in variants[0::2]]
            if "Slide Titles" in labels:
                k = labels.index("Slide Titles")
                st = [x.text for x in list(tp)[sum(counts[:k]):sum(counts[:k + 1])]]
                if len(st) != len(out_slides):
                    self.err("TitlesOfParts 幻灯片标题数 %d ≠ %d" % (len(st), len(out_slides)))
            self.info["titles_of_parts"] = [x.text for x in tp]
        self.info["app"] = {el.tag.split("}")[1]: el.text or "" for el in app if len(el) == 0}
        return self.info

    def check_theme(self, part: str):
        t = self.xml(part)
        cs = t.find(A + "themeElements/" + A + "clrScheme")
        names = [c.tag.replace(A, "") for c in cs] if cs is not None else []
        want = ["dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
                "hlink", "folHlink"]
        if names != want:
            self.err("%s clrScheme 不是 12 色标准顺序：%s" % (part, names))
        fs = t.find(A + "themeElements/" + A + "fontScheme")
        for k in ("majorFont", "minorFont"):
            f = fs.find(A + k) if fs is not None else None
            if f is None or [c.tag.replace(A, "") for c in f][:3] != ["latin", "ea", "cs"]:
                self.err("%s fontScheme/%s 结构错误" % (part, k))
            elif not f.find(A + "ea").get("typeface"):
                self.err("%s %s 的 ea 字体为空" % (part, k))
        fm = t.find(A + "themeElements/" + A + "fmtScheme")
        lists = [c.tag.replace(A, "") for c in fm] if fm is not None else []
        if lists != ["fillStyleLst", "lnStyleLst", "effectStyleLst", "bgFillStyleLst"]:
            self.err("%s fmtScheme 结构错误 %s" % (part, lists))
        else:
            for c in fm:
                if len(c) < 3:
                    self.err("%s %s 少于 3 项" % (part, c.tag))

    def check_table(self, sp: str, tbl):
        cols = tbl.findall(A + "tblGrid/" + A + "gridCol")
        rows = tbl.findall(A + "tr")
        n = len(cols)
        span_down = [0] * n
        for ri, tr in enumerate(rows):
            tcs = tr.findall(A + "tc")
            if len(tcs) != n:
                self.err("%s 表格第 %d 行 tc 数 %d ≠ gridCol %d" % (sp, ri, len(tcs), n))
                continue
            hleft = 0
            for ci, tc in enumerate(tcs):
                if tc.find(A + "txBody") is None or tc.find(A + "tcPr") is None:
                    self.err("%s 表格单元格缺少 txBody/tcPr" % sp)
                h = tc.get("hMerge") == "1"
                v = tc.get("vMerge") == "1"
                if hleft:
                    if not h:
                        self.err("%s 表格 (%d,%d) 应为 hMerge" % (sp, ri, ci))
                    hleft -= 1
                elif h:
                    self.err("%s 表格 (%d,%d) 多余的 hMerge" % (sp, ri, ci))
                if span_down[ci]:
                    if not v:
                        self.err("%s 表格 (%d,%d) 应为 vMerge" % (sp, ri, ci))
                    span_down[ci] -= 1
                elif v:
                    self.err("%s 表格 (%d,%d) 多余的 vMerge" % (sp, ri, ci))
                gs = int(tc.get("gridSpan", "1"))
                rs = int(tc.get("rowSpan", "1"))
                if gs > 1:
                    hleft = gs - 1
                if rs > 1:
                    for k in range(ci, ci + gs):
                        span_down[k] = rs - 1
            if hleft:
                self.err("%s 表格第 %d 行 gridSpan 越界" % (sp, ri))

    def all_texts(self) -> str:
        parts = []
        for s in self.info.get("slides", []):
            parts += s["texts"] + s["notes"]
        parts += list(self.info.get("core", {}).values()) + list(self.info.get("app", {}).values())
        parts += self.info.get("titles_of_parts", [])
        return "\n".join(parts)


# ---------------------------------------------------------------------------
def lo_convert(src: str, fmt: str, outdir: str) -> str:
    prof = "file:///tmp/lo_pptx"
    r = subprocess.run(["soffice", "--headless", "-env:UserInstallation=" + prof, "--convert-to", fmt,
                        "--outdir", outdir, src], capture_output=True, text=True, timeout=180)
    out = os.path.join(outdir, os.path.splitext(os.path.basename(src))[0] + "." + fmt.split(":")[0])
    if r.returncode != 0 or not os.path.exists(out):
        raise RuntimeError("LibreOffice 转换失败 %s: %s %s" % (src, r.stdout, r.stderr))
    return out


def squash(s: str) -> str:
    return re.sub(r"\s+", "", s)


def main(argv=None) -> int:
    argv = argv if argv is not None else sys.argv[1:]
    outdir = argv[0] if argv else SCRATCH
    os.makedirs(outdir, exist_ok=True)
    sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
    from fmtkit.manifest import ManifestBuilder
    from fmtkit._selftest import pptx as st
    from fmtkit.ooxml.pptx import PptxBuilder, make_pptx

    failures = []
    root = os.path.join(outdir, "corpus")
    shutil.rmtree(root, ignore_errors=True)
    mb = ManifestBuilder(root, industry="finance-bank")
    st.run(mb, random.Random(20240520))
    mb.write()
    # 确定性：再生成一次
    root2 = os.path.join(outdir, "corpus2")
    shutil.rmtree(root2, ignore_errors=True)
    mb2 = ManifestBuilder(root2, industry="finance-bank")
    st.run(mb2, random.Random(20240520))
    for e in mb.doc["files"]:
        a = open(os.path.join(root, e["path"]), "rb").read()
        b = open(os.path.join(root2, e["path"]), "rb").read()
        print("[确定性] %s 两次生成字节%s（%d 字节）" % (e["path"], "一致" if a == b else "不一致!", len(a)))
        if a != b:
            failures.append("nondeterministic " + e["path"])

    # 重新生成 Artifact 以拿到 texts / meta
    arts = {"pptx/ops_report.pptx": None, "pptx/ops_report_macro.pptm": None}
    rng = random.Random(20240520)
    arts["pptx/ops_report.pptx"], _ = st._deck(False, rng)
    arts["pptx/ops_report_macro.pptm"], _ = st._deck(True, rng)

    # 额外：不带标记 / 4:3 / 便捷函数的样本，覆盖自动加标记与 make_pptx
    extra = make_pptx([{"title": "Plain deck", "body": ["line one", (1, "line two\nsoft break")]},
                       {"title": "表格", "layout": "content", "table": [["甲", "乙", "丙"], ["1", "2", "3"], ["4", None, None]],
                        "table_merges": [(2, 1, 1, 2)], "hidden": True, "notes": "extra notes 备注"}],
                      properties={"creator": "Tester"}, slide_size=(9144000, 6858000))
    with open(os.path.join(outdir, "extra_4x3.pptx"), "wb") as f:
        f.write(extra.data)
    arts["extra_4x3.pptx"] = extra

    for rel, art in arts.items():
        path = os.path.join(root, rel) if rel.startswith("pptx/") else os.path.join(outdir, rel)
        data = open(path, "rb").read()
        if data != art.data:
            failures.append("artifact 与写盘文件不一致 " + rel)
        rd = Reader(data)
        info = rd.check()
        print("\n== %s ==" % rel)
        print("  主内容类型:", info.get("main_ct"), " vba:", info.get("vba"), info.get("vba_streams", ""),
              "vba_real=%s" % art.meta.get("vba_real"))
        print("  版式:", {k: v["ph"] for k, v in info.get("layouts", {}).items()})
        for s in info.get("slides", []):
            print("  幻灯片%d hidden=%s layout=%s 表格=%d 图片=%d 标题=%r 备注=%r" % (
                s["number"], s["hidden"], s["layout"], s["tables"], s["images"], s["title"], s["notes"]))
        print("  app:", {k: info["app"].get(k) for k in ("Slides", "Notes", "HiddenSlides", "Company", "Manager")})
        print("  TitlesOfParts:", info.get("titles_of_parts"))
        alltext = rd.all_texts()
        missing = [t for t in art.texts if t not in alltext]
        if missing:
            rd.err("Artifact.texts 中有文件里找不到的文字：%r" % missing)
        # meta 中的隐藏 / 备注文字核对
        hid_read = [t for s in info["slides"] if s["hidden"] for t in s["texts"]]
        for t in art.meta["hidden_texts"]:
            if t not in hid_read:
                rd.err("meta.hidden_texts 中 %r 不在隐藏幻灯片里" % t)
        notes_read = [t for s in info["slides"] for t in s["notes"]]
        if notes_read != art.meta["notes_texts"]:
            rd.err("备注文字不一致 %r vs %r" % (notes_read, art.meta["notes_texts"]))
        if rd.errors:
            print("  结构错误:")
            for e in rd.errors:
                print("    -", e)
            failures += [rel + ": " + e for e in rd.errors]
        else:
            print("  独立解析：结构校验全部通过；texts %d 条均可在文件中找到" % len(art.texts))

        # manifest planted 核对
        for e in mb.doc["files"]:
            if e["path"] == rel:
                for p in e["planted"]:
                    ok = p["value"] in alltext
                    via = ""
                    if not ok and p["value"] in "\n".join(e.get("ocr_text") or []):
                        ok, via = True, "（图片文字，对照 ocr_text）"
                    print("  planted %-18s %-40r %s%s" % (p["type"], p["value"], "OK" if ok else "缺失!", via))
                    if not ok:
                        failures.append("planted 缺失 %s %s" % (rel, p["value"]))

        # LibreOffice
        if shutil.which("soffice"):
            lo_dir = tempfile.mkdtemp(prefix="lo_", dir=outdir)
            try:
                pdf = lo_convert(path, "pdf", lo_dir)
                txt = subprocess.run(["pdftotext", "-layout", pdf, "-"], capture_output=True, text=True).stdout
                sq = squash(txt)
                # 图片替代文字（descr）不会出现在 PDF 正文里，排除
                descrs = {c.get("descr") for n_ in [s_["part"] for s_ in info["slides"]]
                          for c in rd.xml(n_).iter(P + "cNvPr") if c.get("descr")}
                vis = [t for s in info["slides"] if not s["hidden"] for t in s["texts"] if t not in descrs]
                miss = [t for t in vis if squash(t) not in sq and not t.startswith("‹")]
                hid_in_pdf = [t for t in hid_read if squash(t) in sq and t not in vis]
                pages = subprocess.run(["pdfinfo", pdf], capture_output=True, text=True).stdout
                pg = re.search(r"Pages:\s+(\d+)", pages)
                print("  LibreOffice→PDF 成功，%s 页；可见幻灯片文字 %d 条，pdftotext 未找到 %d 条 %s" % (
                    pg.group(1) if pg else "?", len(vis), len(miss), miss[:5]))
                print("  隐藏幻灯片文字出现在 PDF 中：%d 条（LibreOffice 默认不导出隐藏页，期望 0）" % len(hid_in_pdf))
                print("  PDF 文字片段:", re.sub(r"\s+", " ", txt)[:160])
                if miss:
                    failures.append("pdftotext 缺字 %s %r" % (rel, miss))
                odp = lo_convert(path, "odp", lo_dir)
                with zipfile.ZipFile(odp) as oz:
                    content = oz.read("content.xml").decode("utf-8")
                    basic = {n: oz.read(n).decode("utf-8", "replace") for n in oz.namelist()
                             if n.startswith("Basic/") and n.endswith(".xml") and "script-l" not in n}
                if art.meta.get("macro"):
                    ok = any("AutoOpen" in v for v in basic.values())
                    print("  LibreOffice 读出 VBA 模块：%s %s" % (sorted(basic), "含 AutoOpen 源码" if ok else "未找到源码!"))
                    if not ok and art.meta.get("vba_real"):
                        failures.append("LibreOffice 未读出 VBA 源码 %s" % rel)
                nroot = ET.fromstring(content)
                NSP = "{urn:oasis:names:tc:opendocument:xmlns:presentation:1.0}"
                NSD = "{urn:oasis:names:tc:opendocument:xmlns:drawing:1.0}"
                pages_el = list(nroot.iter(NSD + "page"))
                notes_txt = []
                for pgel in pages_el:
                    for n in pgel.iter(NSP + "notes"):
                        notes_txt.append("".join(n.itertext()))
                joined = squash("\n".join(notes_txt))
                nmiss = [t for t in art.meta["notes_texts"] if squash(t) not in joined]
                hidden_styles = len(re.findall(r'presentation:visibility="hidden"', content))
                tables = len(re.findall(r"<table:table[ >]", content))
                imgs = content.count("<draw:image")
                print("  LibreOffice→ODP 成功：%d 页，含备注页文字 %d 段（未找到 %d 段 %s），"
                      "visibility=hidden 样式 %d 个，表格 %d 个，图片 %d 个" % (
                          len(pages_el), len(art.meta["notes_texts"]), len(nmiss), nmiss[:3], hidden_styles,
                          tables, imgs))
                if nmiss:
                    failures.append("odp 备注缺失 %s %r" % (rel, nmiss))
                if len(pages_el) != len(info["slides"]):
                    failures.append("odp 页数不符 %s" % rel)
                if art.meta["hidden_slides"] and not hidden_styles:
                    failures.append("odp 中未识别隐藏页 %s" % rel)
            except Exception as ex:  # noqa: BLE001
                print("  LibreOffice 失败:", ex)
                failures.append("LibreOffice %s: %s" % (rel, ex))
        else:
            print("  （未找到 soffice，跳过 LibreOffice 验证）")

    print("\n结果：", "全部通过" if not failures else "失败 %d 项" % len(failures))
    for f in failures:
        print("  !", f)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
