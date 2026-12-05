"""docx / docm 独立验证脚本（仅用于云端 Linux 验证，不是 fmtkit 的运行依赖）。

运行：  cd tools && python3 -m fmtkit._selftest.docx_check [输出目录]

检查项：
  1. 结构：zipfile + xml.etree 解析每个部件；[Content_Types].xml 覆盖所有部件；关系目标存在（External 除外）；
     每个 r:id / r:embed 都能在本部件关系里解析；批注 id 在 comments.xml / commentRangeStart / commentRangeEnd /
     commentReference 四处一致；修订带作者与日期；表格每行网格数一致、vMerge continue 上方有起点；
     docPr id 唯一；图片字节与扩展名一致；docm 主部件内容类型与 vbaProject 关系。
  2. 自写文本抽取：planted 值、Artifact.texts 全部能在文件里找到。
  3. LibreOffice：转 PDF + pdftotext（中文正文、表格、页眉页脚），转 txt，转 odt 后检查批注 / 修订 /
     超链接 / 图片 / 合并单元格 / 隐藏文字是否被识别；pdfimages 统计图片数；file 识别类型。
  4. 确定性：同一种子两次生成，字节完全一致。
"""
from __future__ import annotations

import json
import posixpath
import random
import re
import shutil
import subprocess
import sys
import zipfile
import xml.etree.ElementTree as ET
from pathlib import Path

from ..common import DEFAULT_DT
from ..manifest import ManifestBuilder
from . import docx as selftest_docx
from ..ooxml import _opc

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
RNS = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
PR = "{http://schemas.openxmlformats.org/package/2006/relationships}"
CTNS = "{http://schemas.openxmlformats.org/package/2006/content-types}"
WP = "{http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing}"

DEFAULT_OUT = "/tmp/claude-0/-home-user/9d41a253-5120-552e-883a-71dc305eb2e7/scratchpad/docx"


def rels_name(part: str) -> str:
    d, _, f = part.rpartition("/")
    return (d + "/" if d else "") + "_rels/" + f + ".rels"


def check_package(data: bytes, macro: bool) -> tuple:
    """返回 (errors, info)。"""
    errs, info = [], {}
    zf = zipfile.ZipFile(__import__("io").BytesIO(data))
    names = zf.namelist()
    if len(names) != len(set(names)):
        errs.append("zip 条目重名")
    if zf.testzip() is not None:
        errs.append("zip CRC 错误")
    if names[0] != "[Content_Types].xml":
        errs.append("[Content_Types].xml 不是第一个条目")
    parts = {n: zf.read(n) for n in names}
    trees = {}
    for n, b in parts.items():
        if n.endswith(".xml") or n.endswith(".rels"):
            try:
                trees[n] = ET.fromstring(b)
            except ET.ParseError as e:
                errs.append("XML 不良格式 %s: %s" % (n, e))
    # ---- content types ----
    ct = trees["[Content_Types].xml"]
    defaults = {e.get("Extension").lower(): e.get("ContentType") for e in ct.findall(CTNS + "Default")}
    overrides = {e.get("PartName"): e.get("ContentType") for e in ct.findall(CTNS + "Override")}
    for pn in overrides:
        if pn.lstrip("/") not in parts:
            errs.append("Override 指向不存在的部件 %s" % pn)
    part_ct = {}
    for n in names:
        if n == "[Content_Types].xml":
            continue
        c = overrides.get("/" + n) or defaults.get(n.rsplit(".", 1)[-1].lower())
        if not c:
            errs.append("部件没有内容类型 %s" % n)
        part_ct[n] = c
    info["content_types"] = part_ct
    main_ct = part_ct.get("word/document.xml")
    want = ("application/vnd.ms-word.document.macroEnabled.main+xml" if macro else
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml")
    if main_ct != want:
        errs.append("主部件内容类型错误 %s" % main_ct)
    # ---- 关系 ----
    rels = {}
    for n in names:
        if not n.endswith(".rels"):
            continue
        src_dir = posixpath.dirname(posixpath.dirname(n))
        src = posixpath.join(src_dir, posixpath.basename(n)[:-5]) if posixpath.basename(n) != ".rels" else ""
        if src and src not in parts:
            errs.append("rels 的源部件不存在 %s" % n)
        ids = {}
        for r in trees[n].findall(PR + "Relationship"):
            rid, typ, tgt, mode = r.get("Id"), r.get("Type"), r.get("Target"), r.get("TargetMode")
            if rid in ids:
                errs.append("重复 rId %s in %s" % (rid, n))
            ids[rid] = (typ, tgt, mode)
            if mode == "External":
                continue
            path = posixpath.normpath(posixpath.join(src_dir, tgt)).lstrip("/") if not tgt.startswith("/") \
                else tgt.lstrip("/")
            if path not in parts:
                errs.append("关系目标不存在 %s -> %s" % (n, tgt))
        rels[src] = ids
    root_types = {v[0] for v in rels.get("", {}).values()}
    for t in (_opc.RT_OFFICE_DOC, _opc.RT_CORE, _opc.RT_APP):
        if t not in root_types:
            errs.append("根关系缺少 %s" % t)
    # ---- r:* 引用 ----
    for n, tree in trees.items():
        if n.endswith(".rels") or n == "[Content_Types].xml":
            continue
        for el in tree.iter():
            for k, v in el.attrib.items():
                if k.startswith(RNS):
                    if v not in rels.get(n, {}):
                        errs.append("%s 中 %s=%s 无法解析" % (n, k, v))
    drels = rels.get("word/document.xml", {})
    dtypes = {v[0]: v for v in drels.values()}
    for need in ("/styles", "/settings", "/fontTable"):
        if _opc.R_OFFICE + need not in dtypes:
            errs.append("document.xml.rels 缺少 %s" % need)
    if macro:
        v = dtypes.get(_opc.RT_VBA)
        if not v or part_ct.get("word/vbaProject.bin") != _opc.CT_VBA:
            errs.append("docm 缺少 vbaProject 关系或内容类型")
    # ---- 远程模板 ----
    st = trees.get("word/settings.xml")
    at = st.find(W + "attachedTemplate") if st is not None else None
    if at is not None:
        typ, tgt, mode = rels["word/settings.xml"][at.get(RNS + "id")]
        if not typ.endswith("/attachedTemplate") or mode != "External":
            errs.append("attachedTemplate 关系类型/模式错误")
        info["attached_template"] = tgt
    # ---- 超链接 ----
    links = []
    for n in names:
        if n in trees and n.startswith("word/") and not n.endswith(".rels"):
            for h in trees[n].iter(W + "hyperlink"):
                rid = h.get(RNS + "id")
                typ, tgt, mode = rels[n][rid]
                if not typ.endswith("/hyperlink") or mode != "External":
                    errs.append("超链接关系错误 %s" % rid)
                links.append(tgt)
    info["hyperlinks"] = links
    # ---- 批注 ----
    doc = trees["word/document.xml"]
    cs = trees.get("word/comments.xml")
    cids = {c.get(W + "id") for c in cs.findall(W + "comment")} if cs is not None else set()
    starts = {e.get(W + "id") for e in doc.iter(W + "commentRangeStart")}
    ends = {e.get(W + "id") for e in doc.iter(W + "commentRangeEnd")}
    refs = {e.get(W + "id") for e in doc.iter(W + "commentReference")}
    if not (cids == starts == ends == refs):
        errs.append("批注 id 不一致 comments=%s start=%s end=%s ref=%s" % (cids, starts, ends, refs))
    if cs is not None:
        for c in cs.findall(W + "comment"):
            if not c.get(W + "author") or not c.get(W + "date"):
                errs.append("批注缺作者/日期")
    info["comment_ids"] = sorted(cids, key=int)
    # ---- 修订 ----
    ann_ids = []
    revs = {"ins": 0, "del": 0}
    for n in names:
        if n in trees and re.match(r"word/(document|header\d+|footer\d+)\.xml$", n):
            for tag in ("ins", "del"):
                for e in trees[n].iter(W + tag):
                    revs[tag] += 1
                    if not e.get(W + "author") or not e.get(W + "date"):
                        errs.append("修订缺作者/日期")
                    ann_ids.append(e.get(W + "id"))
    ann_ids += list(cids)
    if len(ann_ids) != len(set(ann_ids)):
        errs.append("批注/修订 id 有重复")
    info["revisions"] = revs
    # w:t 不得出现在 w:del 内；w:delText 不得出现在 w:del 外
    parent = {c: p for p in doc.iter() for c in p}

    def in_del(e):
        while e in parent:
            e = parent[e]
            if e.tag == W + "del":
                return True
        return False
    for e in doc.iter(W + "t"):
        if in_del(e):
            errs.append("w:del 内出现 w:t")
    for e in doc.iter(W + "delText"):
        if not in_del(e):
            errs.append("w:delText 不在 w:del 内")
    # ---- 表格 ----
    tinfo = []
    for tbl in doc.iter(W + "tbl"):
        ncols = len(tbl.find(W + "tblGrid").findall(W + "gridCol"))
        grid_rows = []
        spans = vmerges = 0
        for tr in tbl.findall(W + "tr"):
            row = []
            for tc in tr.findall(W + "tc"):
                pr = tc.find(W + "tcPr")
                gs = pr.find(W + "gridSpan") if pr is not None else None
                vm = pr.find(W + "vMerge") if pr is not None else None
                span = int(gs.get(W + "val")) if gs is not None else 1
                spans += span > 1
                vmv = None if vm is None else (vm.get(W + "val") or "continue")
                vmerges += vm is not None
                row.append((span, vmv))
                if tc.find(W + "p") is None:
                    errs.append("单元格没有段落")
            if sum(s for s, _ in row) != ncols:
                errs.append("表格行网格数 %d != %d" % (sum(s for s, _ in row), ncols))
            grid = []
            for s, v in row:
                grid += [v] * s
            grid_rows.append(grid)
        for ri, g in enumerate(grid_rows):
            for ci, v in enumerate(g):
                if v == "continue" and (ri == 0 or grid_rows[ri - 1][ci] not in ("restart", "continue")):
                    errs.append("vMerge continue 上方没有起点 (%d,%d)" % (ri, ci))
        tinfo.append({"cols": ncols, "rows": len(grid_rows), "gridSpan_cells": spans, "vMerge_cells": vmerges})
    info["tables"] = tinfo
    # ---- 图片 ----
    docpr = []
    for n in names:
        if n in trees and n.startswith("word/"):
            docpr += [e.get("id") for e in trees[n].iter(WP + "docPr")]
    if len(docpr) != len(set(docpr)):
        errs.append("docPr id 重复")
    imgs = []
    for n in names:
        if n.startswith("word/media/"):
            ext = n.rsplit(".", 1)[-1]
            real = _opc.sniff_image_ext(parts[n])
            if real != ext:
                errs.append("图片扩展名与字节不符 %s" % n)
            imgs.append((n, part_ct[n], len(parts[n])))
    info["images"] = imgs
    info["docPr"] = docpr
    # ---- body 最后是 sectPr ----
    body = doc.find(W + "body")
    if body[-1].tag != W + "sectPr":
        errs.append("body 最后一个元素不是 sectPr")
    return errs, info


def extract_text(data: bytes) -> str:
    """自写抽取：段落 w:t / w:delText（w:br→\\n、w:tab→\\t）、批注、页眉页脚、属性、外部关系目标。"""
    zf = zipfile.ZipFile(__import__("io").BytesIO(data))
    out = []
    for n in zf.namelist():
        if re.match(r"word/(document|header\d+|footer\d+|comments)\.xml$", n):
            root = ET.fromstring(zf.read(n))
            for p in root.iter(W + "p"):
                buf = []
                for e in p.iter():
                    if e.tag == W + "t":
                        buf.append(e.text or "")
                    elif e.tag in (W + "br", W + "cr"):
                        buf.append("\n")
                    elif e.tag == W + "tab":
                        buf.append("\t")
                out.append("".join(buf))
                # 删除文字单独再列一次，便于匹配（与 Artifact.texts 的拆法一致）
                for d in p.iter(W + "del"):
                    out.append("".join((e.text or "") if e.tag == W + "delText" else
                                       ("\n" if e.tag == W + "br" else "\t" if e.tag == W + "tab" else "")
                                       for e in d.iter()))
        elif n.startswith("docProps/") and n.endswith(".xml"):
            root = ET.fromstring(zf.read(n))
            out += [e.text for e in root.iter() if e.text and e.text.strip()]
            out += [e.get("name") for e in root.iter() if e.get("name")]
        elif n == "word/vbaProject.bin":
            try:  # fmtkit.vba 自带独立的 MS-OVBA 解压/解析器
                from ..vba import read_vba_project
                out += [m.get("source", "") for m in read_vba_project(zf.read(n)).get("modules", [])]
            except Exception as e:  # 占位 vbaProject.bin
                out.append("<vba unreadable: %s>" % e)
        elif n.endswith(".rels"):
            root = ET.fromstring(zf.read(n))
            out += [r.get("Target") for r in root if r.get("TargetMode") == "External"]
    zf2 = zipfile.ZipFile(__import__("io").BytesIO(data))
    for n in zf2.namelist():
        if re.match(r"word/(document|header\d+|footer\d+)\.xml$", n):
            root = ET.fromstring(zf2.read(n))
            out += [e.get("descr") for e in root.iter(WP + "docPr") if e.get("descr")]
            out += [e.get(W + "tooltip") for e in root.iter(W + "hyperlink") if e.get(W + "tooltip")]
    return "\n".join(out)


def sh(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, timeout=180, **kw)


def lo_checks(path: Path, outdir: Path, expect_pdf: list, report: dict):
    if not shutil.which("soffice"):
        report["lo_pdf_rc"] = None
        print("  SKIP LibreOffice 交叉验证：本机没有 soffice")
        return
    prof = "file:///tmp/lo_docx"
    r = sh(["soffice", "--headless", "-env:UserInstallation=" + prof, "--convert-to", "pdf", "--outdir",
            str(outdir), str(path)])
    pdf = outdir / (path.stem + ".pdf")
    report["lo_pdf_rc"] = r.returncode
    report["lo_pdf_stdout"] = r.stdout.strip()[-300:]
    ok = pdf.is_file()
    report["pdf_ok"] = ok
    if ok:
        txt = sh(["pdftotext", "-enc", "UTF-8", str(pdf), "-"]).stdout
        report["pdftotext_head"] = txt[:600]
        report["pdf_found"] = {s: (s in txt) for s in expect_pdf}
        report["pdf_pages"] = txt.count("\f")
        imgs = sh(["pdfimages", "-list", str(pdf)]).stdout.strip().splitlines()[2:]
        report["pdf_images"] = len(imgs)
    r = sh(["soffice", "--headless", "-env:UserInstallation=" + prof, "--convert-to", "txt:Text (encoded):UTF8",
            "--outdir", str(outdir), str(path)])
    t = outdir / (path.stem + ".txt")
    if t.is_file():
        tx = t.read_text(encoding="utf-8", errors="replace")
        report["lo_txt_found"] = {s: (s in tx) for s in expect_pdf}
    r = sh(["soffice", "--headless", "-env:UserInstallation=" + prof, "--convert-to", "odt", "--outdir",
            str(outdir), str(path)])
    odt = outdir / (path.stem + ".odt")
    if odt.is_file():
        z = zipfile.ZipFile(odt)
        c = z.read("content.xml").decode("utf-8")
        st = z.read("styles.xml").decode("utf-8")
        report["odt"] = {
            "annotations": c.count("<office:annotation>") + c.count("<office:annotation "),
            "changed_regions": c.count("<text:changed-region"),
            "insertions": c.count("<text:insertion"),
            "deletions": c.count("<text:deletion"),
            "links": re.findall(r'xlink:href="([^"]+)"', c),
            "images": c.count("<draw:image"),
            "covered_cells": c.count("<table:covered-table-cell"),
            "spanned": re.findall(r'table:number-(?:columns|rows)-spanned="(\d+)"', c),
            "hidden_style": ('text:display="none"' in c) or ('text:display="none"' in st),
            "header_in_styles": "澜川商业银行股份有限公司 内部资料" in st,
            "lists": c.count("<text:list "),
            "basic_modules": sorted(n for n in z.namelist() if n.startswith("Basic/") and n.endswith(".xml")
                                    and not n.endswith("script-lb.xml") and not n.endswith("script-lc.xml")),
        }


def edge_cases(out: Path) -> list:
    """边界用例：make_docx、空文档、横向、首页/偶数页页眉、页眉图片、相邻表格、表格结尾、特殊字符。"""
    from ..ooxml import docx as D
    png, jpg = selftest_docx.tiny_png(), selftest_docx.tiny_jpeg()
    cases = {}
    cases["empty"] = D.DocxBuilder().build()
    cases["make_docx"] = D.make_docx(
        blocks=[{"heading": "标题 0", "level": 0}, "普通段落 & <转义> \"引号\" \x01控制符",
                {"p": "隐藏段", "hidden": True}, {"table": [["a", "b"], ["c"]], "merges": [(1, 0, 1, 1)]},
                {"table": [["x"]], "header": False}, {"bullets": ["一", ("二", 2)]}, {"numbered": ["甲", "乙"]},
                {"numbered": ["丙"]}, {"image": jpg, "height_cm": 2}, {"link": "邮件", "url": "mailto:a@example.com"},
                {"ins": "插入段", "author": "A&B <x>"}, {"del": "删除段"}, {"page_break": True},
                {"table": [["末尾表格"]]}],
        title='标题"&<>', author="作者 <A&B>", company="公司&Co", header="页眉", footer="页脚",
        footer_page_number=True, custom_properties={"n": 3, "f": 1.5, "b": False, "s": "值", "d": DEFAULT_DT},
        attached_template="https://templates.example.com/x/中文 模板.dotm", landscape=True, track_revisions=True)
    b = D.DocxBuilder()
    b.paragraph("首页/偶数页页眉 " + "TEST SAMPLE - FICTIONAL DATA")
    b.header(["默认页眉", D.DocxImage(png, width_cm=1)], "default")
    b.header("首页页眉", "first")
    b.header(["偶数页 ", D.DocxLink("链接", "https://example.com/even")], "even")
    b.footer([D.DocxIns("页脚插入"), D.DocxDel("页脚删除")], "even")
    b.paragraph([D.DocxImage(png), D.DocxImage(png, width_cm=30)])
    cases["hf_kinds"] = b.build()
    try:
        D.DocxBuilder().header([D.DocxComment("x", "y")]).build()
        cases["comment_in_header_raises"] = None
    except ValueError:
        pass
    res = []
    for name, art in cases.items():
        if art is None:
            res.append({"case": name, "PASS": False, "error": "未抛出 ValueError"})
            continue
        errs, info = check_package(art.data, art.ext == "docm")
        blob = extract_text(art.data)
        miss = [t for t in art.texts if t not in blob]
        p = out / ("edge_" + name + ".docx")
        p.write_bytes(art.data)
        d = out / "lo_edge"
        d.mkdir(exist_ok=True)
        if shutil.which("soffice"):
            sh(["soffice", "--headless", "-env:UserInstallation=file:///tmp/lo_docx", "--convert-to", "pdf",
                "--outdir", str(d), str(p)])
            pdf_ok = (d / (p.stem + ".pdf")).is_file()
        else:
            pdf_ok = None          # 本机没有 LibreOffice：跳过转换，不算失败
        res.append({"case": name, "struct_errors": errs, "texts_missing": miss, "pdf_ok": pdf_ok,
                    "PASS": not errs and not miss and pdf_ok is not False})
    return res


def main(argv=None):
    argv = argv if argv is not None else sys.argv[1:]
    out = Path(argv[0] if argv else DEFAULT_OUT)
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    ok = True
    # ---- 生成两次 ----
    mbs = []
    for k in ("a", "b"):
        mb = ManifestBuilder(out / ("corpus_" + k), industry="finance-bank")
        selftest_docx.run(mb, random.Random(20240520))
        mb.write()
        mbs.append(mb)
    report = {"files": []}
    for e in mbs[0].doc["files"]:
        p1 = out / "corpus_a" / e["path"]
        p2 = out / "corpus_b" / e["path"]
        data = p1.read_bytes()
        same = data == p2.read_bytes()
        macro = e["format"] == "docm"
        errs, info = check_package(data, macro)
        blob = extract_text(data)
        ocr = "\n".join(e.get("ocr_text") or [])     # 图片里的文字按 README 只对照 ocr_text
        missing_planted = [pl["value"] for pl in e["planted"] if pl["value"] not in blob and pl["value"] not in ocr]
        # Artifact.texts 校验：用同一构建重新生成，逐条对比
        rng = random.Random(20240520)
        b, _ = selftest_docx.build_sample(rng, "docx")
        if macro:
            b, _ = selftest_docx.build_sample(rng, "docm")
        art = b.build(macro=macro, vba_module_code='Sub AutoOpen()\r\n  \' TEST SAMPLE - FICTIONAL DATA\r\nEnd Sub\r\n') \
            if macro else b.build()
        texts_missing = [t for t in art.texts if t not in blob]
        rep = {"path": e["path"], "bytes": len(data), "deterministic": same, "rebuild_equal": art.data == data,
               "struct_errors": errs, "missing_planted": missing_planted, "texts_missing": texts_missing,
               "n_texts": len(art.texts), "parts": art.meta["parts"], "info": {k: v for k, v in info.items()
                                                                                if k != "content_types"},
               "vba_is_real": art.meta.get("vba_is_real"),
               "file": sh(["file", "-b", str(p1)]).stdout.strip() if shutil.which("file") else "（本机没有 file 命令）"}
        # file 识别内嵌图片
        zf = zipfile.ZipFile(p1)
        for n in zf.namelist():
            if n.startswith("word/media/") and shutil.which("file"):
                tmp = out / ("media_" + n.rsplit("/", 1)[1])
                tmp.write_bytes(zf.read(n))
                rep.setdefault("media_file", {})[n] = sh(["file", "-b", str(tmp)]).stdout.strip()
        expect = ["核心网络运维交接说明", "一、概述", "核心交换机", "汇聚交换机", "198.51.100.10",
                  "合计：3 台设备（虚构）", "澜川商业银行股份有限公司 内部资料", "TEST SAMPLE - FICTIONAL DATA", "交接 Wiki 页面",
                  "共享盘交接清单", "王强", "整段插入", "核对设备清单"]
        lo_dir = out / ("lo_" + p1.stem)
        lo_dir.mkdir(exist_ok=True)
        lo_checks(p1, lo_dir, expect, rep)
        rep["pdf_has_hidden_text"] = None
        pdf = lo_dir / (p1.stem + ".pdf")
        if pdf.is_file():
            txt = sh(["pdftotext", "-enc", "UTF-8", str(pdf), "-"]).stdout
            rep["pdf_has_hidden_text"] = any(pl["value"] in txt for pl in e["planted"]
                                             if pl.get("where", "").startswith("隐藏"))
        have_lo = shutil.which("soffice") is not None
        if macro and rep.get("vba_is_real") and have_lo:
            rep["lo_imported_vba"] = "Basic/VBAProject/Module1.xml" in rep.get("odt", {}).get("basic_modules", [])
        else:
            rep["lo_imported_vba"] = None
        # 没有 LibreOffice 时 PDF 转换与宏导入两项跳过，其余结构 / 确定性 / 文本检查照常判定
        lo_ok = (rep.get("pdf_ok") and all(rep.get("pdf_found", {}).values())) if have_lo else True
        good = (rep["lo_imported_vba"] is not False and same and rep["rebuild_equal"] and not errs and not missing_planted and not texts_missing
                and lo_ok)
        rep["PASS"] = bool(good)
        ok = ok and good
        report["files"].append(rep)
    report["edge_cases"] = edge_cases(out)
    ok = ok and all(r["PASS"] for r in report["edge_cases"])
    print(json.dumps(report, ensure_ascii=False, indent=1))
    print("OVERALL:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
