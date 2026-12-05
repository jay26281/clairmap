"""结构特征检测：核对 manifest 中声明的 features 是否真的存在于文件中（供 validate 使用）。

detect(data, name, kind, ex, password=None) -> Detection
    found      在文件中检测到的特征代码
    checkable  本文件类型能可靠检测的特征（声明了却没检测到 → validate 报错）
    quiet      能检测、但"检测到而未声明"不值得提醒的特征（如几乎每个 Office 文件都有的文档属性）
    why        找不到时的说明

只用标准库；检测规则对应 ir.md 第 3、4、8、10 节中的结构（批注、修订、隐藏表 / 行 / 列 / 文字 / 幻灯片、
备注、文档属性、合并单元格、图片 OCR、外部引用、PDF 动作、压缩包嵌套与文件名编码、邮件附件、编码、
键路径）。password_required 与 extension_mismatch 由 validate 自己核对，这里不处理。
"""
from __future__ import annotations

import email
import email.policy
import io
import re
import zipfile
from dataclasses import dataclass, field
from typing import Dict, Optional, Set

from . import extract as X

OOXML_KINDS = {"docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "vsdx", "vsdm"}
ODF_KINDS = {"odt", "ods", "odp"}
ARCHIVE_KINDS = {"zip", "7z", "tar", "gzip", "gz", "bz2", "xz", "rar", "tgz"}
CONFIG_EXTS = (".json", ".jsonl", ".yaml", ".yml", ".toml", ".ini", ".cfg", ".conf", ".properties", ".env", ".xml",
               ".config", ".plist", ".tfvars", ".tf")
_SENSITIVE_KEY = re.compile(
    r"""(?imx)
    (?:^|[\s{,"'\[])
    ["']?[\w.\-\[\]]*?(?:password|passwd|pwd|secret|token|access[_-]?key|secret[_-]?key|private[_-]?key|credential|
      community|psk|apikey|api[_-]key)[\w.\-]*["']?
    \s*(?:[:=]|\s=\s)""")
# UNC 路径 \\server\share：排除 Win32 设备命名空间 \\.\ 与 \\?\，也排除 JSON / C / .reg 里转义过的本地路径
# （如 "D:\\dir\\x"：前面紧挨盘符冒号、字母数字或反斜杠的双反斜杠不是 UNC 开头）
_UNC = re.compile(r"(?<![A-Za-z0-9:\\])\\\\(?![.?]\\)[A-Za-z0-9_.\-]+\\[^\s\"'<>|]+")
# 转义形式的 UNC：\\\\server\\share（排除转义的设备命名空间 \\\\.\\）
_UNC_ESCAPED = re.compile(r"(?<![A-Za-z0-9:\\])\\\\\\\\(?![.?]\\\\)[A-Za-z0-9_.\-]+\\\\")


@dataclass
class Detection:
    found: Set[str] = field(default_factory=set)
    checkable: Set[str] = field(default_factory=set)
    quiet: Set[str] = field(default_factory=set)
    why: Dict[str, str] = field(default_factory=dict)

    def mark(self, code: str, present: bool, why: str = "", quiet: bool = False) -> None:
        self.checkable.add(code)
        if quiet:
            self.quiet.add(code)
        if present:
            self.found.add(code)
        elif why:
            self.why[code] = why


def _zip(data: bytes) -> Optional[zipfile.ZipFile]:
    try:
        return zipfile.ZipFile(io.BytesIO(data))
    except (zipfile.BadZipFile, ValueError, OSError):
        return None


def _read(z: zipfile.ZipFile, n: str) -> bytes:
    try:
        return z.read(n)
    except Exception:  # noqa: BLE001
        return b""


def _ooxml(det: Detection, z: zipfile.ZipFile, kind: str) -> None:
    names = z.namelist()
    low = [n.lower() for n in names]
    rels = b"".join(_read(z, n) for n in names if n.endswith(".rels"))
    det.mark("macro_flag", any(n.endswith("vbaproject.bin") for n in low), "包内没有 vbaProject.bin")
    det.mark("embedded_image_ocr", any(re.search(r"/media/.+\.(png|jpe?g|gif|bmp|tiff?|webp|emf|wmf)$", n) for n in low),
             "包内没有 media 图片", quiet=True)
    core = _read(z, "docProps/core.xml") + _read(z, "docProps/app.xml") + _read(z, "docProps/custom.xml")
    has_props = bool(re.search(rb"<(?:dc:creator|dc:title|cp:keywords|dc:description|dc:subject|cp:lastModifiedBy|"
                               rb"Company|Manager)>[^<]+<", core)) or "docprops/custom.xml" in low
    det.mark("doc_properties", has_props, "docProps 中没有作者 / 标题 / 公司等属性", quiet=True)
    ext_img = re.search(rb'Type="[^"]*/image"[^>]*TargetMode="External"|TargetMode="External"[^>]*Type="[^"]*/image"',
                        rels)
    det.mark("external_image", bool(ext_img), "没有 TargetMode=External 的图片关系")
    det.mark("unc_path", bool(re.search(rb'Target="(?:file:///)?(?:\\\\|%5C%5C|//)[^"]+"', rels, re.I)) or
             bool(_UNC.search(rels.decode("utf-8", "replace"))), "关系中没有 UNC 目标")
    if kind in ("docx", "docm"):
        doc = _read(z, "word/document.xml")
        det.mark("comment", b"<w:comment " in _read(z, "word/comments.xml") or b"<w:comment>" in _read(z, "word/comments.xml"),
                 "word/comments.xml 中没有批注")
        det.mark("revision", bool(re.search(rb"<w:(?:ins|del)\b", doc)), "document.xml 中没有 w:ins / w:del")
        det.mark("hidden_text", b"<w:vanish/>" in doc or b"<w:vanish " in doc or b"<w:specVanish" in doc,
                 "document.xml 中没有 w:vanish")
        det.mark("merged_cells", bool(re.search(rb"<w:gridSpan |<w:vMerge", doc)), "表格中没有 gridSpan / vMerge")
        srels = _read(z, "word/_rels/settings.xml.rels")
        det.mark("external_template", b"attachedTemplate" in srels and b'TargetMode="External"' in srels,
                 "settings.xml.rels 中没有外部 attachedTemplate")
    elif kind in ("xlsx", "xlsm"):
        wb = _read(z, "xl/workbook.xml")
        det.mark("hidden_sheet", b'state="hidden"' in wb, "workbook.xml 中没有 state=hidden 的工作表")
        det.mark("very_hidden_sheet", b'state="veryHidden"' in wb, "workbook.xml 中没有 state=veryHidden 的工作表")
        sheets = [n for n in names if re.match(r"xl/worksheets/sheet\d+\.xml$", n)]
        sx = [_read(z, n) for n in sheets]
        det.mark("hidden_row", any(re.search(rb"<row [^>]*hidden=\"(?:1|true)\"", s) for s in sx), "没有 hidden=1 的行")
        det.mark("hidden_column", any(re.search(rb"<col [^>]*hidden=\"(?:1|true)\"", s) for s in sx), "没有 hidden=1 的列")
        det.mark("merged_cells", any(b"<mergeCell " in s for s in sx), "没有 mergeCell")
        det.mark("comment", any(re.match(r"xl/(?:comments\d*|threadedcomments/.+)\.xml$", n) for n in low),
                 "没有批注部件")
        det.mark("large_table", any(len(re.findall(rb"<row[ >]", s)) >= 500 for s in sx), "没有 ≥ 500 行的工作表")
    elif kind in ("pptx", "pptm"):
        slides = [n for n in names if re.match(r"ppt/slides/slide\d+\.xml$", n)]
        det.mark("hidden_slide", any(re.search(rb"<p:sld [^>]*show=\"(?:0|false)\"", _read(z, n)) for n in slides),
                 "没有 show=0 的幻灯片")
        det.mark("speaker_notes", any(n.startswith("ppt/notesslides/") and n.endswith(".xml") for n in low),
                 "没有 notesSlides")
        det.mark("comment", any(n.startswith("ppt/comments/") for n in low), "没有 ppt/comments")
        det.mark("merged_cells", any(re.search(rb'gridSpan="|rowSpan="|hMerge="1"|vMerge="1"', _read(z, n))
                                     for n in slides), "表格中没有合并单元格")


def _odf(det: Detection, z: zipfile.ZipFile, kind: str) -> None:
    content = _read(z, "content.xml")
    det.mark("comment", b"<office:annotation" in content, "content.xml 中没有 office:annotation")
    det.mark("revision", b"<text:tracked-changes" in content and b"<text:changed-region" in content,
             "content.xml 中没有修订")
    det.mark("doc_properties", bool(re.search(rb"<(?:dc:creator|dc:title|meta:initial-creator|meta:user-defined)[^>]*>[^<]+<",
                                              _read(z, "meta.xml"))), "meta.xml 中没有作者 / 标题", quiet=True)
    det.mark("embedded_image_ocr", any(n.lower().startswith("pictures/") for n in z.namelist()),
             "没有 Pictures/ 图片", quiet=True)
    det.mark("macro_flag", any(n.startswith("Basic/") and n.endswith(".xml") and "script-lc" not in n
                                for n in z.namelist()), "没有 Basic/ 宏模块")
    if kind == "odp":
        det.mark("speaker_notes", bool(re.search(rb"<presentation:notes[^>]*>.*?<text:p[^>]*>[^<]+", content, re.S)),
                 "没有带文字的 presentation:notes")
        det.mark("hidden_slide", b'presentation:visibility="hidden"' in content or b'draw:display="false"' in content,
                 "没有隐藏的幻灯片", quiet=True)
    if kind == "ods":
        det.mark("merged_cells", b"table:number-columns-spanned=" in content or b"table:number-rows-spanned=" in content,
                 "没有合并单元格")
    if kind == "odt":
        det.mark("hidden_text", b"<text:hidden-text" in content or b'text:display="none"' in content,
                 "没有隐藏文字", quiet=True)


def _archive(det: Detection, data: bytes, kind: str, ex) -> None:
    members = list(getattr(ex, "members", []) or [])
    # tar.gz / tgz / tar.bz2 / tar.xz 中的那一层 tar 是格式本身，不算嵌套
    wrapped_tar = kind in ("gzip", "gz", "bz2", "xz", "tgz")
    nested = [n for n, k, _ in members if k in ARCHIVE_KINDS
              and not (wrapped_tar and k == "tar" and n.count("!") <= 1)]
    det.mark("nested_archive", bool(nested), "成员中没有压缩包")
    if kind == "zip":
        z = _zip(data)
        gbk = False
        if z is not None:
            for zi in z.infolist():
                if zi.flag_bits & 0x800:
                    continue
                raw = zi.filename.encode("cp437", "replace")
                if any(b > 0x7F for b in raw):
                    try:
                        raw.decode("gbk")
                        gbk = True
                    except UnicodeDecodeError:
                        pass
        det.mark("gbk_filename", gbk, "没有未设 UTF-8 标志、按 GBK 编码的文件名")


def _mail(det: Detection, data: bytes, kind: str) -> None:
    if kind == "mime":
        try:
            msg = email.message_from_bytes(data, policy=email.policy.default)
        except Exception:  # noqa: BLE001
            return
        att = False
        ext_img = False
        for part in msg.walk():
            cd = (part.get("Content-Disposition") or "").lower()
            if cd.startswith("attachment") or (part.get_filename() and not part.get("Content-ID")):
                att = True
            if part.get_content_type() == "text/html":
                try:
                    h = part.get_content()
                except Exception:  # noqa: BLE001
                    h = ""
                if re.search(r"<img[^>]+src=[\"']https?://", h, re.I):
                    ext_img = True
        det.mark("attachment", att, "邮件没有附件部分")
        det.mark("external_image", ext_img, "HTML 正文没有外链图片", quiet=True)
    elif kind == "msg":
        det.mark("attachment", "__attach_version1.0_".encode("utf-16-le") in data, "MSG 中没有 __attach 存储")


def _text(det: Detection, data: bytes, name: str, kind: str) -> None:
    bom = X.detect_bom(data)
    non_utf8 = bool(bom and bom[0] not in ("utf-8", "utf-8-sig"))
    if not non_utf8:
        try:
            data.decode("utf-8")
        except UnicodeDecodeError:
            non_utf8 = True
    det.mark("non_utf8_encoding", non_utf8, "文件是 UTF-8 编码")


def detect(data: bytes, name: str, kind: str, ex=None, password: Optional[str] = None) -> Detection:
    det = Detection()
    k = kind
    payload = data
    if kind == "ooxml-encrypted" and password:
        try:
            c = X.CFB(data)
            names = {p.rsplit("/", 1)[-1]: p for p in c.streams}
            payload = X.ooxml_decrypt(c.streams[names["EncryptionInfo"]], c.streams[names["EncryptedPackage"]], password)
            k = X.sniff(payload, "")
            if k == "zip":
                low = name.lower()
                for e in ("docm", "docx", "xlsm", "xlsx", "pptm", "pptx"):
                    if low.endswith("." + e):
                        k = e
        except Exception:  # noqa: BLE001
            return det
    if k in OOXML_KINDS:
        z = _zip(payload)
        if z is not None:
            _ooxml(det, z, k)
    elif k in ODF_KINDS:
        z = _zip(payload)
        if z is not None:
            _odf(det, z, k)
    elif k in ARCHIVE_KINDS:
        _archive(det, payload, k, ex)
    elif k in ("mime", "msg"):
        _mail(det, payload, k)
    elif k == "pdf":
        det.mark("pdf_uri_action", bool(re.search(rb"/S\s*/URI", payload)), "没有 /S /URI 动作")
        det.mark("pdf_launch_action", bool(re.search(rb"/S\s*/Launch", payload)), "没有 /S /Launch 动作")
    elif k == "cfb":
        det.mark("macro_flag", any(s.encode("utf-16-le") in payload for s in ("_VBA_PROJECT", "Macros")),
                 "CFB 中没有 VBA 工程存储")
    if k in X.TEXT_KINDS or k in ("text", "csv"):
        _text(det, payload, name, k)
        low = name.lower()
        if low.endswith(CONFIG_EXTS) or k in ("json", "xml"):
            corpus = ex.corpus() if ex is not None else ""
            txt = "\n".join(getattr(ex, "texts", []) or []) if ex is not None else ""
            det.mark("key_path_config", bool(_SENSITIVE_KEY.search(txt or corpus)), "没有含 password / secret / token 的键",
                     quiet=True)
        if low.endswith((".csv", ".tsv")):
            n = payload.count(b"\n")
            det.mark("large_table", n >= 500, "不足 500 行")
    if ex is not None:
        c = ex.corpus()
        if _UNC.search(c) or _UNC_ESCAPED.search(c):
            det.found.add("unc_path")
            det.checkable.add("unc_path")
    return det
