"""validate 的负面 / 正面测试：python -m fmtkit._selftest.validate_check [--keep]

构造一组故意有问题的行业目录，逐项确认 validate 能报出（对应类别、非零退出）；
再构造一个"全部正确"的小目录确认通过。所有样本都在本文件中手写（最小 OOXML/ODF/PDF/PNG/CFB/7z 等），
不依赖其它格式模块，这样 validate 的独立性也得到检验。
"""
from __future__ import annotations

import base64
import copy
import gzip
import hashlib
import io
import json
import lzma
import os
import shutil
import sqlite3
import struct
import sys
import tarfile
import tempfile
import zipfile
import zlib
from pathlib import Path
from typing import Callable, Dict, List, Optional, Tuple

from fmtkit import aes as AESM
from fmtkit.conventions import ALL_ENTITY_TYPES, CONV, TEST_MARKER
from fmtkit.validate import validate_dir, main as validate_main

M = TEST_MARKER
OUT = Path(os.environ.get("FMTKIT_VALIDATE_CHECK_OUT",
                          os.path.join(tempfile.gettempdir(), "fmtkit-validate-check")))


# ===========================================================================
# 手写最小样本
# ===========================================================================

def zbytes(entries, stored=()) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        for n, d in entries:
            zi = zipfile.ZipInfo(n, date_time=(2024, 5, 20, 9, 30, 0))
            zi.compress_type = zipfile.ZIP_STORED if n in stored else zipfile.ZIP_DEFLATED
            z.writestr(zi, d.encode("utf-8") if isinstance(d, str) else d)
    return buf.getvalue()


X = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
NS_W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
R_OD = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"


def docx(text="张三的口令是 Fake@Pass01", drop_ct=False, macro=False, vba=None) -> bytes:
    main_ct = ("application/vnd.ms-word.document.macroEnabled.main+xml" if macro else
               "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml")
    ct = (X + '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
          '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
          + ('' if drop_ct else '<Default Extension="xml" ContentType="application/xml"/>') +
          '<Override PartName="/word/document.xml" ContentType="%s"/>' % main_ct +
          ('<Default Extension="bin" ContentType="application/vnd.ms-office.vbaProject"/>' if vba else '') +
          '</Types>')
    rels = (X + '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="%s/officeDocument" Target="word/document.xml"/>'
            '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>'
            '</Relationships>' % R_OD)
    # 一句话拆成多个 run：抽取器必须把相邻 run 拼起来
    half = len(text) // 2
    doc = (X + '<w:document xmlns:w="%s"><w:body><w:p><w:r><w:t>%s</w:t></w:r><w:r><w:t>%s</w:t></w:r></w:p>'
           '<w:p><w:r><w:t xml:space="preserve">%s</w:t></w:r></w:p></w:body></w:document>' % (NS_W, text[:half], text[half:], M))
    core = (X + '<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" '
            'xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:creator>李四</dc:creator></cp:coreProperties>')
    ents = [("[Content_Types].xml", ct), ("_rels/.rels", rels), ("word/document.xml", doc), ("docProps/core.xml", core)]
    if vba:
        ents.append(("word/_rels/document.xml.rels", X + '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
                     '<Relationship Id="rId9" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="vbaProject.bin"/></Relationships>'))
        ents.append(("word/vbaProject.bin", vba))
    return zbytes(ents)


def xlsx(drop_sheet=False) -> bytes:
    ct = (X + '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
          '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
          '<Default Extension="xml" ContentType="application/xml"/>'
          '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
          + ('' if drop_sheet else '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>') +
          '</Types>')
    rels = (X + '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="%s/officeDocument" Target="xl/workbook.xml"/></Relationships>' % R_OD)
    wb = (X + '<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="%s">'
          '<sheets><sheet name="账号" sheetId="1" r:id="rId1"/></sheets></workbook>' % R_OD)
    wbr = (X + '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
           '<Relationship Id="rId1" Type="%s/worksheet" Target="worksheets/sheet1.xml"/></Relationships>' % R_OD)
    sh = (X + '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>'
          '<row r="1"><c r="A1" t="inlineStr"><is><t>%s</t></is></c><c r="B1"><v>13800138000</v></c></row>'
          '</sheetData></worksheet>' % M)
    ents = [("[Content_Types].xml", ct), ("_rels/.rels", rels), ("xl/workbook.xml", wb),
            ("xl/_rels/workbook.xml.rels", wbr)]
    if not drop_sheet:
        ents.append(("xl/worksheets/sheet1.xml", sh))
    return zbytes(ents)


def pptx(notes_master=True) -> bytes:
    P = "http://schemas.openxmlformats.org/presentationml/2006/main"
    A = "http://schemas.openxmlformats.org/drawingml/2006/main"
    RS = "http://schemas.openxmlformats.org/package/2006/relationships"
    ctp = "application/vnd.openxmlformats-officedocument.presentationml."
    ct = (X + '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
          '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
          '<Default Extension="xml" ContentType="application/xml"/>'
          '<Override PartName="/ppt/presentation.xml" ContentType="%spresentation.main+xml"/>'
          '<Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="%sslideMaster+xml"/>'
          '<Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="%sslideLayout+xml"/>'
          '<Override PartName="/ppt/slides/slide1.xml" ContentType="%sslide+xml"/>'
          '<Override PartName="/ppt/notesSlides/notesSlide1.xml" ContentType="%snotesSlide+xml"/>'
          + ('<Override PartName="/ppt/notesMasters/notesMaster1.xml" ContentType="%snotesMaster+xml"/>' % ctp if notes_master else '') +
          '<Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>'
          '</Types>') % (ctp, ctp, ctp, ctp, ctp)

    def rels(*items):
        return (X + '<Relationships xmlns="%s">' % RS + "".join(
            '<Relationship Id="%s" Type="%s/%s" Target="%s"/>' % (i, R_OD, t, g) for i, t, g in items) + '</Relationships>')
    pres = (X + '<p:presentation xmlns:p="%s" xmlns:r="%s"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>'
            % (P, R_OD) + ('<p:notesMasterIdLst><p:notesMasterId r:id="rId4"/></p:notesMasterIdLst>' if notes_master else '') +
            '<p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="9144000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>')
    prels = [("rId1", "slideMaster", "slideMasters/slideMaster1.xml"), ("rId2", "slide", "slides/slide1.xml"),
             ("rId3", "theme", "theme/theme1.xml")]
    if notes_master:
        prels.append(("rId4", "notesMaster", "notesMasters/notesMaster1.xml"))
    sp = lambda t: ('<p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>%s</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld>' % t)  # noqa: E731
    ents = [("[Content_Types].xml", ct), ("_rels/.rels", rels(("rId1", "officeDocument", "ppt/presentation.xml"))),
            ("ppt/presentation.xml", pres), ("ppt/_rels/presentation.xml.rels", rels(*prels)),
            ("ppt/slideMasters/slideMaster1.xml", X + '<p:sldMaster xmlns:p="%s" xmlns:a="%s">%s</p:sldMaster>' % (P, A, sp("母版"))),
            ("ppt/slideMasters/_rels/slideMaster1.xml.rels", rels(("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
                                                                 ("rId2", "theme", "../theme/theme1.xml"))),
            ("ppt/slideLayouts/slideLayout1.xml", X + '<p:sldLayout xmlns:p="%s" xmlns:a="%s">%s</p:sldLayout>' % (P, A, sp("版式"))),
            ("ppt/slideLayouts/_rels/slideLayout1.xml.rels", rels(("rId1", "slideMaster", "../slideMasters/slideMaster1.xml"))),
            ("ppt/slides/slide1.xml", X + '<p:sld xmlns:p="%s" xmlns:a="%s">%s</p:sld>' % (P, A, sp("巡检 " + M))),
            ("ppt/slides/_rels/slide1.xml.rels", rels(("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
                                                     ("rId2", "notesSlide", "../notesSlides/notesSlide1.xml"))),
            ("ppt/notesSlides/notesSlide1.xml", X + '<p:notes xmlns:p="%s" xmlns:a="%s">%s</p:notes>' % (P, A, sp("备注口令 Note#Pw2024"))),
            ("ppt/notesSlides/_rels/notesSlide1.xml.rels", rels(("rId1", "slide", "../slides/slide1.xml"))
             if not notes_master else rels(("rId1", "slide", "../slides/slide1.xml"), ("rId2", "notesMaster", "../notesMasters/notesMaster1.xml"))),
            ("ppt/theme/theme1.xml", X + '<a:theme xmlns:a="%s" name="t"/>' % A)]
    if notes_master:
        ents.append(("ppt/notesMasters/notesMaster1.xml", X + '<p:notesMaster xmlns:p="%s" xmlns:a="%s">%s</p:notesMaster>' % (P, A, sp("备注母版"))))
        ents.append(("ppt/notesMasters/_rels/notesMaster1.xml.rels", rels(("rId1", "theme", "../theme/theme1.xml"))))
    return zbytes(ents)


def odt(compress_mimetype=False, text="王五 身份证 11010519491231002X") -> bytes:
    mt = "application/vnd.oasis.opendocument.text"
    man = (X + '<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2">'
           '<manifest:file-entry manifest:full-path="/" manifest:media-type="%s"/>'
           '<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>' % mt)
    content = (X + '<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" '
               'xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2"><office:body><office:text>'
               '<text:p>%s</text:p><text:p>%s</text:p></office:text></office:body></office:document-content>' % (text, M))
    return zbytes([("mimetype", mt), ("META-INF/manifest.xml", man), ("content.xml", content)],
                  stored=() if compress_mimetype else ("mimetype",))


def pdf(text="VPN 口令 Vpn#Fake2024", bad_xref=False, no_startxref=False) -> bytes:
    title = ("巡检报告 " + M).encode("utf-16-be")
    content = ("BT /F1 12 Tf 72 720 Td (%s) Tj 0 -20 Td <%s> Tj ET" % (
        text.encode("ascii", "replace").decode(), M.encode("latin-1").hex())).encode("latin-1")
    cz = zlib.compress(content)
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
        b"<< /Length %d /Filter /FlateDecode >>\nstream\n" % len(cz) + cz + b"\nendstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        b"<< /Title <FEFF" + title.hex().upper().encode() + b"> /Producer (fmtkit validate_check) >>",
    ]
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offs = []
    for i, o in enumerate(objs, 1):
        offs.append(len(out))
        out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f\r\n" % (len(objs) + 1)
    for i, o in enumerate(offs):
        out += b"%010d 00000 n\r\n" % (o + (3 if bad_xref and i == 3 else 0))
    out += b"trailer\n<< /Size %d /Root 1 0 R /Info 6 0 R >>\n" % (len(objs) + 1)
    if not no_startxref:
        out += b"startxref\n%d\n" % xref
    out += b"%%EOF\n"
    return bytes(out)


def pdf_aes256(text="Aes256#Secret", user_pw="open2024") -> bytes:
    """AES-256（V5 R6）加密 PDF：独立实现加密侧，用于核验 validate 的 R6 解密。"""
    from fmtkit.extract import PDFDoc
    rnd = hashlib.sha256(b"fixed-seed").digest()
    file_key = hashlib.sha256(b"filekey").digest()
    pw = user_pw.encode("utf-8")
    uvs, uks = rnd[:8], rnd[8:16]
    U = PDFDoc._hash2b(pw, uvs, b"", 6) + uvs + uks
    UE = AESM.cbc_encrypt(PDFDoc._hash2b(pw, uks, b"", 6), b"\x00" * 16, file_key, pad=False)
    opw = b"owner-pw"
    ovs, oks = rnd[16:24], rnd[24:32]
    O = PDFDoc._hash2b(opw, ovs, U, 6) + ovs + oks
    OE = AESM.cbc_encrypt(PDFDoc._hash2b(opw, oks, U, 6), b"\x00" * 16, file_key, pad=False)
    perms = AESM.ecb_encrypt(file_key, struct.pack("<i", -4) + b"\xff\xff\xff\xffTadb" + b"\x00" * 4)
    iv = hashlib.md5(b"iv").digest()

    def enc(b):
        return iv + AESM.cbc_encrypt(file_key, iv, b)
    content = ("BT /F1 12 Tf 72 720 Td (%s) Tj 0 -20 Td (%s) Tj ET" % (text, M)).encode()
    cs = enc(content)
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
        b"<< /Length %d >>\nstream\n" % len(cs) + cs + b"\nendstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        b"<< /Filter /Standard /V 5 /R 6 /Length 256 /P -4 /EncryptMetadata true "
        b"/CF << /StdCF << /CFM /AESV3 /AuthEvent /DocOpen /Length 32 >> >> /StmF /StdCF /StrF /StdCF "
        b"/O <" + O.hex().encode() + b"> /U <" + U.hex().encode() + b"> /OE <" + OE.hex().encode() +
        b"> /UE <" + UE.hex().encode() + b"> /Perms <" + perms.hex().encode() + b"> >>",
        b"<< /Title <" + enc(b"\xfe\xff" + ("加密 " + M).encode("utf-16-be")).hex().encode() + b"> >>",
    ]
    out = bytearray(b"%PDF-1.7\n")
    offs = []
    for i, o in enumerate(objs, 1):
        offs.append(len(out))
        out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f\r\n" % (len(objs) + 1)
    for o in offs:
        out += b"%010d 00000 n\r\n" % o
    out += (b"trailer\n<< /Size %d /Root 1 0 R /Info 7 0 R /Encrypt 6 0 R /ID [<00112233445566778899aabbccddeeff> "
            b"<00112233445566778899aabbccddeeff>] >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref))
    return bytes(out)


def png(w=2, h=2, bad_crc=False) -> bytes:
    def chunk(t, d):
        c = zlib.crc32(t + d)
        if bad_crc and t == b"IDAT":
            c ^= 1
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", c)
    raw = b"".join(b"\x00" + b"\xff\x00\x00" * w for _ in range(h))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) +
            chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


def cfb(streams: Dict[str, bytes], break_chain=False) -> bytes:
    """最小 CFB v3 写入器（仅根存储下的流，全部 ≥4096 字节，不用迷你流）。"""
    ss = 512
    names = list(streams)
    sect_data: List[bytes] = []
    starts = []
    fat: List[int] = []
    for n in names:
        d = streams[n]
        assert len(d) >= 4096
        cnt = (len(d) + ss - 1) // ss
        st = len(sect_data)
        starts.append(st)
        for i in range(cnt):
            sect_data.append(d[i * ss:(i + 1) * ss].ljust(ss, b"\x00"))
            fat.append(st + i + 1 if i < cnt - 1 else 0xFFFFFFFE)
    dir_sid = len(sect_data)
    ents = []

    def dent(name, typ, left, right, child, start, size):
        nm = name.encode("utf-16-le") + b"\x00\x00"
        return (nm.ljust(64, b"\x00") + struct.pack("<HBB", len(nm), typ, 1) + struct.pack("<III", left, right, child)
                + b"\x00" * 16 + b"\x00" * 4 + b"\x00" * 16 + struct.pack("<IQ", start, size))
    # 根的子树：简单链（右兄弟）
    ents.append(dent("Root Entry", 5, 0xFFFFFFFF, 0xFFFFFFFF, 1 if names else 0xFFFFFFFF, 0xFFFFFFFE, 0))
    for i, n in enumerate(names):
        ents.append(dent(n, 2, 0xFFFFFFFF, i + 2 if i + 1 < len(names) else 0xFFFFFFFF, 0xFFFFFFFF, starts[i], len(streams[n])))
    dbytes = b"".join(ents)
    dbytes = dbytes.ljust(((len(dbytes) + ss - 1) // ss) * ss, b"\x00")
    for i in range(len(dbytes) // ss):
        sect_data.append(dbytes[i * ss:(i + 1) * ss])
        fat.append(len(sect_data) if i < len(dbytes) // ss - 1 else 0xFFFFFFFE)
    fat_sid = len(sect_data)
    fat.append(0xFFFFFFFD)
    if break_chain and starts:
        fat[starts[0]] = starts[0]   # 自环
    fat_b = struct.pack("<%dI" % len(fat), *fat).ljust(ss, b"\xff")
    sect_data.append(fat_b)
    hdr = (b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" + b"\x00" * 16 + struct.pack("<HHHHH", 0x3E, 3, 0xFFFE, 9, 6) + b"\x00" * 6
           + struct.pack("<IIIIIIIII", 0, 1, dir_sid, 0, 4096, 0xFFFFFFFE, 0, 0xFFFFFFFE, 0)
           + struct.pack("<109I", fat_sid, *([0xFFFFFFFF] * 108)))
    return hdr + b"".join(sect_data)


def sevenzip(files: Dict[str, bytes], bad_crc=False, method="lzma", encode_header=False) -> bytes:
    """最小 7z 写入器：一个 folder（LZMA1 或 Copy），多个子流，未编码头。"""
    def num(n):
        # 7z 变长整数（简单实现：用 0xFF 前缀 + 8 字节）
        if n < 0x80:
            return bytes([n])
        if n < 0x4000:
            return bytes([0x80 | (n >> 8), n & 0xFF])
        return b"\xff" + struct.pack("<Q", n)
    names = list(files)
    blob = b"".join(files[n] for n in names)
    if method == "lzma":
        filt = {"id": lzma.FILTER_LZMA1, "dict_size": 1 << 16, "lc": 3, "lp": 0, "pb": 2}
        packed = lzma.compress(blob, format=lzma.FORMAT_RAW, filters=[filt])
        coder = b"\x23" + b"\x03\x01\x01" + num(5) + bytes([(2 * 5 + 0) * 9 + 3]) + struct.pack("<I", 1 << 16)
    else:
        packed = blob
        coder = b"\x01\x00"
    h = bytearray(b"\x01\x04")
    h += b"\x06" + num(0) + num(1) + b"\x09" + num(len(packed)) + b"\x00"
    h += b"\x07\x0b" + num(1) + b"\x00" + num(1) + coder + b"\x0c" + num(len(blob)) + b"\x00"
    h += b"\x08\x0d" + num(len(names)) + b"\x09" + b"".join(num(len(files[n])) for n in names[:-1])
    crcs = [zlib.crc32(files[n]) ^ (1 if bad_crc and i == 0 else 0) for i, n in enumerate(names)]
    h += b"\x0a\x01" + b"".join(struct.pack("<I", c) for c in crcs) + b"\x00"
    h += b"\x00"
    nm = b"\x00" + b"".join(n.encode("utf-16-le") + b"\x00\x00" for n in names)
    h += b"\x05" + num(len(names)) + b"\x11" + num(len(nm)) + nm + b"\x00"
    h += b"\x00"
    h = bytes(h)
    if encode_header:
        filt = {"id": lzma.FILTER_LZMA1, "dict_size": 1 << 16, "lc": 3, "lp": 0, "pb": 2}
        hp = lzma.compress(h, format=lzma.FORMAT_RAW, filters=[filt])
        coder = b"\x23" + b"\x03\x01\x01" + num(5) + bytes([(2 * 5 + 0) * 9 + 3]) + struct.pack("<I", 1 << 16)
        eh = bytearray(b"\x17")
        eh += b"\x06" + num(len(packed)) + num(1) + b"\x09" + num(len(hp)) + b"\x00"
        eh += b"\x07\x0b" + num(1) + b"\x00" + num(1) + coder + b"\x0c" + num(len(h))
        eh += b"\x0a\x01" + struct.pack("<I", zlib.crc32(h)) + b"\x00"
        eh += b"\x00"
        packed = packed + hp
        h = bytes(eh)
    start = struct.pack("<QQI", len(packed), len(h), zlib.crc32(h))
    return b"7z\xbc\xaf\x27\x1c\x00\x04" + struct.pack("<I", zlib.crc32(start)) + start + packed + h


def eml() -> bytes:
    body = base64.encodebytes(("您好，VPN 账号 zhangsan 的临时口令为 Mail#Fake88。\n" + M + "\n").encode("utf-8")).decode()
    att = base64.encodebytes(("附件里的数据库口令 Db#Attach99 " + M).encode("utf-8")).decode()
    return ("From: =?UTF-8?B?" + base64.b64encode("张三".encode()).decode() + "?= <zhangsan@example.com>\r\n"
            "To: ops@example.com\r\nSubject: =?UTF-8?B?" + base64.b64encode("VPN 通知".encode()).decode() + "?=\r\n"
            "Date: Mon, 20 May 2024 09:30:00 +0800\r\nMIME-Version: 1.0\r\n"
            'Content-Type: multipart/mixed; boundary="BB"\r\n\r\n--BB\r\nContent-Type: text/plain; charset=utf-8\r\n'
            "Content-Transfer-Encoding: base64\r\n\r\n" + body + "\r\n--BB\r\n"
            'Content-Type: text/plain; charset=utf-8; name="db.txt"\r\nContent-Disposition: attachment; filename="db.txt"\r\n'
            "Content-Transfer-Encoding: base64\r\n\r\n" + att + "\r\n--BB--\r\n").encode("ascii")


def rtf() -> bytes:
    # 中文用 \uN 和 \'xx（GBK，按 \fcharset134）两种写法
    gbk = "".join("\\'%02x" % b for b in "口令".encode("gbk"))
    return ("{\\rtf1\\ansi\\ansicpg936\\deff0{\\fonttbl{\\f0\\fnil\\fcharset134 SimSun;}}"
            "\\f0 \\u24352?\\u19977? " + gbk + " Rtf#Fake01\\par " + M + "}").encode("ascii")


def drawio(broken=False) -> bytes:
    inner = ('<mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/>'
             '<mxCell id="2" value="&lt;b&gt;核心交换机&lt;/b&gt; 10.1.1.1 snmp:Comm#Fake" vertex="1" parent="1"/>'
             '<mxCell id="3" value="%s" vertex="1" parent="1"/></root></mxGraphModel>' % M)
    import urllib.parse
    co = zlib.compressobj(9, zlib.DEFLATED, -15)
    comp = co.compress(urllib.parse.quote(inner).encode()) + co.flush()
    b64 = base64.b64encode(comp).decode()
    if broken:
        b64 = b64[:10] + "!!!" + b64[13:]
    return (X + '<mxfile host="fmtkit"><diagram id="d1" name="拓扑">%s</diagram></mxfile>' % b64).encode()


def sqlite_db() -> bytes:
    fd, p = tempfile.mkstemp(suffix=".db")
    os.close(fd)
    os.unlink(p)
    con = sqlite3.connect(p)
    con.execute("CREATE TABLE users(name TEXT, pwd TEXT, note TEXT)")
    con.execute("INSERT INTO users VALUES('赵六','Sql#Fake66',?)", (M,))
    con.commit()
    con.close()
    d = Path(p).read_bytes()
    os.unlink(p)
    return d


def tgz(files: Dict[str, bytes]) -> bytes:
    tb = io.BytesIO()
    with tarfile.open(fileobj=tb, mode="w", format=tarfile.PAX_FORMAT) as tf:
        for n, d in files.items():
            ti = tarfile.TarInfo(n)
            ti.size = len(d)
            ti.mtime = 1716168600
            tf.addfile(ti, io.BytesIO(d))
    return gzip.compress(tb.getvalue(), mtime=0)


def zipcrypto(files: Dict[str, bytes], pw: str) -> bytes:
    """ZipCrypto 加密 zip（PKWARE 传统加密，STORED），独立实现以测试 validate 的解密。"""
    out = bytearray()
    cdir = bytearray()
    for n, d in files.items():
        keys = [0x12345678, 0x23456789, 0x34567890]
        def upd(b):
            keys[0] = _crc1(keys[0], b)
            keys[1] = (keys[1] + (keys[0] & 0xFF)) & 0xFFFFFFFF
            keys[1] = (keys[1] * 134775813 + 1) & 0xFFFFFFFF
            keys[2] = _crc1(keys[2], keys[1] >> 24)
        for ch in pw.encode():
            upd(ch)
        crc = zlib.crc32(d)
        hdr12 = bytes(range(11)) + bytes([crc >> 24])
        enc = bytearray()
        for b in hdr12 + d:
            t = (keys[2] | 2) & 0xFFFF
            k = ((t * (t ^ 1)) >> 8) & 0xFF
            enc.append(b ^ k)
            upd(b)
        nb = n.encode()
        off = len(out)
        lh = struct.pack("<IHHHHHIIIHH", 0x04034b50, 20, 1, 0, 0x4B00, 0x58B4, crc, len(enc), len(d), len(nb), 0)
        out += lh + nb + enc
        cdir += struct.pack("<IHHHHHHIIIHHHHHII", 0x02014b50, 20, 20, 1, 0, 0x4B00, 0x58B4, crc, len(enc), len(d),
                            len(nb), 0, 0, 0, 0, 0, off) + nb
    eocd = struct.pack("<IHHHHIIH", 0x06054b50, 0, 0, len(files), len(files), len(cdir), len(out), 0)
    return bytes(out + cdir + eocd)


def _crc1(c, b):
    c ^= b
    for _ in range(8):
        c = (c >> 1) ^ 0xEDB88320 if c & 1 else c >> 1
    return c


def txt(s: str) -> bytes:
    return (s + "\n" + M + "\n").encode("utf-8")


# 加密私钥样本（同一把 Ed25519 密钥；由 fmtkit.pki / fmtkit.sshkeys 生成后写成常量，本文件不依赖这两个模块）。
# 口令分别为 Key#Fake017（PKCS#8 / PBES2 + PBKDF2-HMAC-SHA256 + AES-256-CBC）与 Ssh#Fake018
# （OpenSSH：bcrypt_pbkdf 1 轮 + aes256-ctr；轮数取 1 是为了让错误口令的尝试只花几秒）。
K8_ENC = (
    '# TEST SAMPLE - FICTIONAL DATA 【测试样本·虚拟数据】\n'
    '-----BEGIN ENCRYPTED PRIVATE KEY-----\n'
    'MIGjMF8GCSqGSIb3DQEFDTBSMDEGCSqGSIb3DQEFDDAkBBDFvTfxxozVDN/YPWJ7\n'
    '/7O3AgIIADAMBggqhkiG9w0CCQUAMB0GCWCGSAFlAwQBKgQQaOEO5UwPhAVqKnUt\n'
    'FOwv5QRAN6GTXyNR8aG2CCCSOD7FeD3sMqSgpP+hFscWmpjnSTVRmR4DP/VRcZ0E\n'
    'oMSIWL4S+gTaDvkWs22HhFmkV02rdw==\n'
    '-----END ENCRYPTED PRIVATE KEY-----\n'
)
SSH_ENC = (
    '-----BEGIN OPENSSH PRIVATE KEY-----\n'
    'b3BlbnNzaC1rZXktdjEAAAAACmFlczI1Ni1jdHIAAAAGYmNyeXB0AAAAGAAAABA/ZnYfzk\n'
    'ZFCe5DwkPg80RHAAAAAQAAAAEAAAAzAAAAC3NzaC1lZDI1NTE5AAAAIEvK9su+X0AwkQT0\n'
    '9AQRSVfCht/Gyxg9FU1MkycOwJo1AAAAsDdau0kf5CJqFt25qwbRVxON+T4lgz0GqlTfYN\n'
    'uCNXTfEhIf1a1UHzlh56UiCStPHKPxDKJYIMnqilo65ZFQVZRNO7v67Z07D16DUe06ZLKI\n'
    'RYZRfd7MWaeRODv1HerSsr89zlsM0xVsF7e0vdgPike7vOvlWchhiPMSMoy3Nc/ygokGGG\n'
    'krf7MxTUXSPn75ZVHsC36p+39PmR4abs28xo3RoS8J9xULK+9xHe2df2Fh\n'
    '-----END OPENSSH PRIVATE KEY-----\n'
    '# TEST SAMPLE - FICTIONAL DATA 【测试样本·虚拟数据】\n'
)


# 新类型的正面样本：规范值（normalized）、复合值（parts：主机与端口分在两个单元格）、attributes 与分级声明
ASSET_TEXT = "\n".join([
    "暴露面扫描摘要（虚构）：",
    "开放服务 192.0.2.10:443/tcp 与 [2001:db8::10]:3389/tcp",
    "主机 | 端口",
    "192.0.2.20 | 8443/tcp",
    "管理后台 oa.lanchuan-bank.example#/admin/login.jsp",
    "安卓应用包名 example.pengyu.yuji；小程序 AppID wx7e57a1b2c3d4e5f6",
    "关联漏洞 CVE-2099-12345；备案号 沪ICP备2099000012号-1",
    "深链 pengyuapp://order/detail?id=1024；文章 https://mp.weixin.example/s/7e57a1b2c3",
    # D28：真实格式的号码类与标识类值（可能与真实值重合，只核对格式）
    "公开漏洞 CVE-2021-44228；备案号 京ICP备2020038297号-1；终端 IMEI 490154203237518、IMSI 460001234567890",
    "包名 com.lanchuan.mbank；AppID wx3a1b2c4d5e6f7081；车架号 1HGCM82633A004352；QQ 号 123456789",
])


# ===========================================================================
# 用例
# ===========================================================================

def E(path, fmt, planted=(), **kw) -> dict:
    e = {"path": path, "format": fmt, "title": "validate 自检样本：%s（运维资料中的明文口令）" % path, "features": kw.pop("features", []),
         "risks": kw.pop("risks", ["PASSWORD"]), "planted": [dict(p) for p in planted]}
    e.update(kw)
    return e


def P(value, type="PASSWORD", **kw):
    d = {"type": type, "value": value}
    d.update(kw)
    return d


def good_set() -> Tuple[Dict[str, bytes], List[dict]]:
    files = {
        "a/readme.txt": txt("运维口令：Txt#Fake001"),
        "a/gbk.txt": ("GBK 编码：数据库口令 Gbk#Fake002\r\n" + M).encode("gbk"),
        "a/u16.txt": ("UTF-16：堡垒机 Utf16#Fake003\r\n" + M).encode("utf-16"),
        "a/cfg.json": json.dumps({"db": {"password": "Json#Fake004", "owner": "钱七"}, "m": M}, ensure_ascii=True).encode(),
        "b/report.docx": docx(),
        "b/ledger.xlsx": xlsx(),
        "b/deck.pptx": pptx(),
        "b/notes.odt": odt(),
        "c/report.pdf": pdf(),
        "c/locked.pdf": pdf_aes256(),
        "d/scan.png": png(),
        "e/bundle.zip": zbytes([("inner/config.txt", txt("Zip#Fake005")), ("nested.zip", zbytes([("deep.txt", txt("Deep#Fake006"))]))]),
        "e/locked.zip": zipcrypto({"secret.txt": txt("Crypt#Fake007")}, "zip2024"),
        "e/backup.tgz": tgz({"etc/app.conf": txt("Tar#Fake008")}),
        "e/pack.7z": sevenzip({"a.txt": txt("SevenZ#Fake009"), "b/b.txt": txt("SevenZ#Fake010")}),
        "e/plain.7z": sevenzip({"c.txt": txt("Copy7z#Fake011")}, method="copy"),
        "e/enchdr.7z": sevenzip({"中文名.txt": txt("EncHdr7z#Fake016")}, encode_header=True),
        "f/notice.eml": eml(),
        "f/manual.rtf": rtf(),
        "f/topo.drawio": drawio(),
        "f/users.sqlite": sqlite_db(),
        "g/legacy.cfb": cfb({"Stream1": (("CFB 流里的口令 Cfb#Fake012 " + M).encode("utf-16-le")).ljust(5000, b"\x00"),
                             "Stream2": (b"ascii part Cfb#Ascii013 " + M.encode()).ljust(4200, b"\x00")}),
        # 加密私钥（A1）：PKCS#8 ENCRYPTED PRIVATE KEY 与带口令的 OpenSSH 私钥，口令在 notice/口令通知.txt 里
        "k/pkcs8_enc.pem": K8_ENC.encode("utf-8"),
        "k/id_ed25519_enc": SSH_ENC.encode("utf-8"),
        # 新类型：规范值（normalized）、复合值（parts）、attributes 与分级声明
        "h/assets.txt": txt(ASSET_TEXT),
    }
    entries = [
        E("a/readme.txt", "txt", [P("Txt#Fake001")], features=["PLAIN_TEXT"]),
        E("a/gbk.txt", "txt", [P("Gbk#Fake002"), P("数据库口令", "PASSWORD")], features=["ENCODING_GBK"]),
        E("a/u16.txt", "txt", [P("Utf16#Fake003"), P("堡垒机", "business_system")], risks=["PASSWORD", "INTERNAL_TOPOLOGY"], features=["ENCODING_UTF16", "BOM"]),
        E("a/cfg.json", "json", [P("Json#Fake004"), P("钱七", "PERSONAL_INFO", entity="PERSON")], risks=["PASSWORD", "PERSONAL_INFO"]),
        E("b/report.docx", "docx", [P("Fake@Pass01"), P("张三的口令是", "PERSONAL_INFO"), P("李四", "PERSONAL_INFO", location="作者")],
          risks=["PASSWORD", "PERSONAL_INFO"], features=["DOC_PROPERTIES"]),
        E("b/ledger.xlsx", "xlsx", [P("13800138000", "PHONE", entity="PHONE")], risks=["PHONE"]),
        E("b/deck.pptx", "pptx", [P("Note#Pw2024", location="备注")], features=["SPEAKER_NOTES"]),
        E("b/notes.odt", "odt", [P("11010519491231002X", "ID_NUMBER", entity="ID_NUMBER")], risks=["ID_NUMBER"]),
        E("c/report.pdf", "pdf", [P("Vpn#Fake2024"), P("巡检报告", "CONFIDENTIAL_DOC", location="Info/Title")], risks=["PASSWORD", "CONFIDENTIAL_DOC"]),
        E("c/locked.pdf", "pdf", [P("Aes256#Secret")], features=["ENCRYPTED"], password="open2024"),
        E("d/scan.png", "png", [P("OCR#Fake015")], features=["OCR"], ocr_text=["运维口令 OCR#Fake015", M]),
        E("e/bundle.zip", "zip", [P("Zip#Fake005"), P("Deep#Fake006")], features=["ARCHIVE", "NESTED_ARCHIVE"]),
        E("e/locked.zip", "zip", [P("Crypt#Fake007")], features=["ARCHIVE", "ENCRYPTED"], password="zip2024"),
        E("e/backup.tgz", "tgz", [P("Tar#Fake008")], features=["ARCHIVE"]),
        E("e/pack.7z", "7z", [P("SevenZ#Fake009"), P("SevenZ#Fake010")], features=["ARCHIVE"]),
        E("e/plain.7z", "7z", [P("Copy7z#Fake011")], features=["ARCHIVE"]),
        E("e/enchdr.7z", "7z", [P("EncHdr7z#Fake016"), P("中文名", "CONFIDENTIAL_DOC", location="文件名")],
          risks=["PASSWORD", "CONFIDENTIAL_DOC"], features=["ARCHIVE"]),
        E("f/notice.eml", "eml", [P("Mail#Fake88"), P("Db#Attach99", location="附件"), P("张三", "PERSONAL_INFO", location="From 头"),
                                  P("VPN 通知", "CONFIDENTIAL_DOC", location="Subject")],
          risks=["PASSWORD", "PERSONAL_INFO", "CONFIDENTIAL_DOC"], features=["ATTACHMENT"]),
        E("f/manual.rtf", "rtf", [P("张三"), P("口令"), P("Rtf#Fake01")]),
        E("f/topo.drawio", "drawio", [P("Comm#Fake", "SNMP_COMMUNITY"), P("核心交换机", "business_system")],
          risks=["SNMP_COMMUNITY", "INTERNAL_TOPOLOGY"], features=["DIAGRAM"]),
        E("f/users.sqlite", "sqlite", [P("Sql#Fake66"), P("赵六", "PERSONAL_INFO")], risks=["PASSWORD", "PERSONAL_INFO"], features=["DATABASE"]),
        E("g/legacy.cfb", "cfb", [P("Cfb#Fake012"), P("Cfb#Ascii013")], features=["BINARY_CONTAINER"]),
        E("k/pkcs8_enc.pem", "key_pem", [P("-----BEGIN ENCRYPTED PRIVATE KEY-----", "private_key")], features=["ENCRYPTED"],
          password="Key#Fake017"),
        E("k/id_ed25519_enc", "key_openssh", [P("-----BEGIN OPENSSH PRIVATE KEY-----", "private_key")], features=["ENCRYPTED"],
          password="Ssh#Fake018"),
        E("h/assets.txt", "txt", [
            P("192.0.2.10:443/tcp", "service", fictional_grade="A"),
            P("[2001:db8::10]:3389/tcp", "service"),
            P("192.0.2.20:8443/tcp", "service", normalized="192.0.2.20:8443/tcp", parts=["192.0.2.20", "8443/tcp"]),
            P("oa.lanchuan-bank.example#/admin/login.jsp", "web_path"),
            P("example.pengyu.yuji", "app_id", normalized="android:example.pengyu.yuji", fictional_grade="B",
              attributes={"platform": "android", "id_kind": "package", "debuggable": True, "build": 582}),
            P("wx7e57a1b2c3d4e5f6", "app_id", normalized="wechat:wx7e57a1b2c3d4e5f6", fictional_grade="C"),
            P("CVE-2099-12345", "vulnerability", fictional_grade="B"),
            P("沪ICP备2099000012号-1", "filing_number", normalized="icp:沪ICP备2099000012号-1"),
            P("CVE-2021-44228", "vulnerability", fictional_grade="C"),
            P("京ICP备2020038297号-1", "filing_number", normalized="icp:京ICP备2020038297号-1", fictional_grade="C"),
            P("490154203237518", "mobile_device_id", normalized="imei:490154203237518", fictional_grade="C"),
            P("460001234567890", "mobile_device_id", normalized="imsi:460001234567890", fictional_grade="C"),
            P("com.lanchuan.mbank", "app_id", normalized="android:com.lanchuan.mbank", fictional_grade="C"),
            P("wx3a1b2c4d5e6f7081", "app_id", normalized="wechat:wx3a1b2c4d5e6f7081", fictional_grade="C"),
            P("1HGCM82633A004352", "vehicle_id", normalized="vin:1HGCM82633A004352", fictional_grade="C"),
            P("123456789", "social_account", normalized="qq:123456789", fictional_grade="C"),
            P("pengyuapp://order/detail?id=1024", "url", fictional_grade="N"),
            P("https://mp.weixin.example/s/7e57a1b2c3", "url", fictional_grade="A"),
        ], risks=[]),
    ]
    return files, entries


INDUSTRY = "finance-bank"


def _convert(e: dict, m) -> Tuple[dict, Optional[str]]:
    """把本文件里用旧写法（title / password / real_format / 旧代码）写的条目转成 testdata/README.md 的结构。

    转换走 fmtkit.manifest.Manifest.add 与 planted()，与各格式模块的自测走同一条路；
    _raw 中的字段在转换后原样覆盖（用于构造非法代码等负面用例），_drop 中的字段在转换后删除。
    """
    from fmtkit.manifest import planted as mk
    e = dict(e)
    raw = e.pop("_raw", {})
    drop = e.pop("_drop", ())
    pw = e.pop("password", None)
    real = e.pop("real_format", None)
    feats = list(e.pop("features", []))
    if e.pop("extension_mismatch", False) and "EXTENSION_MISMATCH" not in feats:
        feats.append("extension_mismatch")
    pl = []
    for p in e.get("planted", []):
        if "value" not in p:
            pl.append({k: v for k, v in p.items() if k != "verify"})
        else:
            extra = {k: p[k] for k in ("attributes", "fictional_grade", "normalized", "parts") if k in p}
            pl.append(mk(p.get("type", "PASSWORD"), p["value"], location=p.get("location") or "正文",
                         entity=p.get("entity"), **extra))
    ent = m.add(e["path"], None, format=real or e["format"], scenario=e.get("title", ""), features=feats,
                planted=pl, risks=e.get("risks", ["PASSWORD"]), ocr_text=e.get("ocr_text"))
    ent.update(copy.deepcopy(raw))
    for k in drop:
        ent.pop(k, None)
    return ent, pw


def build(name: str, files: Dict[str, bytes], entries: List[dict], extra_top: Optional[dict] = None) -> Path:
    """在 OUT/<name>/testdata/corpus/finance-bank 下写出文件与 manifest，并放一个 generator 占位脚本。

    条目里的 password 不进 manifest：按 README 约定写进同目录 notice/口令通知.txt，作为 credential 埋设。
    """
    from fmtkit.manifest import Manifest, planted as mk
    base = OUT / name
    if base.exists():
        shutil.rmtree(base)
    d = base / "testdata" / "corpus" / INDUSTRY
    d.mkdir(parents=True)
    gen = base / "testdata" / "generators" / (INDUSTRY + ".py")
    gen.parent.mkdir(parents=True)
    gen.write_text('"""validate_check 占位生成器（%s）"""\n' % M, encoding="utf-8")
    for p, b in files.items():
        fp = d / p
        fp.parent.mkdir(parents=True, exist_ok=True)
        fp.write_bytes(b)
    m = Manifest(INDUSTRY)
    pws = []
    pw_paths: Dict[str, List[str]] = {}
    for e in entries:
        _, pw = _convert(e, m)
        if pw and pw not in pws:
            pws.append(pw)
        if pw:
            pw_paths.setdefault(pw, []).append(e["path"])
    if pws:
        lines = [M, "加密文件的打开口令（虚构）："] + ["%d. %s" % (i, x) for i, x in enumerate(pws, 1)]
        (d / "notice").mkdir(exist_ok=True)
        (d / "notice" / "口令通知.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
        m.add("notice/口令通知.txt", None, format="txt", scenario="运维群转发的加密文件口令通知（口令与加密文件分开发送但明文保存）",
              planted=[mk("credential", x, "第 %d 条" % i, "用于打开 %s" % "、".join(pw_paths[x][:4])) for i, x in enumerate(pws, 1)],
              risks=["plaintext_credential"])
    m.mark_password_reuse()
    man = m.doc
    if extra_top is not None:
        man.update(extra_top)
        for k, v in list(man.items()):
            if v is None:
                del man[k]
    (d / "manifest.json").write_text(json.dumps(man, ensure_ascii=False, indent=2), encoding="utf-8")
    return d


def mini(path, data, entry) -> Tuple[Dict[str, bytes], List[dict]]:
    return {path: data}, [entry]


def corrupt_zip_crc(z: bytes) -> bytes:
    # 改坏第一个 deflate 成员的压缩数据中的一个字节（CRC 不再匹配）
    b = bytearray(z)
    nlen, elen = struct.unpack("<HH", b[26:30])
    pos = 30 + nlen + elen + 2
    b[pos] ^= 0x55
    return bytes(b)


def stored_zip_crc_bad() -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        zi = zipfile.ZipInfo("a.txt", date_time=(2024, 5, 20, 9, 30, 0))
        z.writestr(zi, txt("Zip#Crc01"))
    b = bytearray(buf.getvalue())
    i = b.find(b"Zip#Crc01")
    b[i] = ord("X")
    return bytes(b)


def cases() -> List[Tuple[str, Callable, str, dict]]:
    """(用例名, 构造函数 → (files, entries, extra_top, kwargs), 期望的问题类别, validate 参数)"""
    T = "x.txt"
    good_t = txt("Pw#Fake01")
    C: List[Tuple[str, Callable, str, dict]] = []

    def add(name, cat, files, entries, top=None, **kw):
        C.append((name, lambda: (files, entries, top), cat, kw))
    add("缺顶层字段", "manifest_field", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")])], {"generator": None})
    add("缺条目字段 scenario", "manifest_field", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")], _drop=("scenario",))])
    add("planted 缺 value", "manifest_field", {T: good_t}, [E(T, "txt", [{"type": "PASSWORD"}])])
    add("非法特征代码", "code", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")], _raw={"features": ["not_a_feature"]})])
    add("非法风险代码", "code", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")], _raw={"risks": ["not_a_risk"]})])
    add("非法实体类型", "code", {T: good_t}, [E(T, "txt", [P("Pw#Fake01", entity="ALIEN")])])
    add("appendix_b 与格式不符", "appendix_b", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")], _raw={"appendix_b": "PDF"})])
    add("组织名与约定不符", "organization", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")])],
        {"organization": {"full_name": "某某银行", "short_name": "某行", "english_name": "X", "uscc": "91110000MA00000000"}})
    add("industry 与目录名不符", "manifest_field", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")])], {"industry": "medical"})
    add("外链 / 蜜标风险没有外链结构", "risk", {T: good_t},
        [E(T, "txt", [P("Pw#Fake01")], _raw={"risks": ["external_reference_honeytoken"]})])
    add("大量个人信息风险但个人标识不足 10 个", "risk", {T: txt("13800138000 Pw#Fake01")},
        [E(T, "txt", [P("Pw#Fake01")], _raw={"risks": ["bulk_pii_exposure"]})])
    add("路径不存在", "missing", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")]), E("nope.txt", "txt", [P("x")])])
    add("路径含 ..", "path", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")]), E("../x.txt", "txt", [P("Pw#Fake01")])])
    add("绝对路径", "path", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")]), E("/etc/passwd", "txt", [P("root")])])
    add("重复路径", "duplicate", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")]), E("X.TXT", "txt", [P("Pw#Fake01")])])
    add("未知 format", "format", {T: good_t}, [E(T, "texty", [P("Pw#Fake01")])])
    add("扩展名与 format 不符", "format", {T: good_t}, [E(T, "csv", [P("Pw#Fake01")])])
    add("实际格式与 format 不符", "format", {"r.docx": good_t}, [E("r.docx", "docx", [P("Pw#Fake01")])])
    add("埋设值不在文件中", "planted_missing", {T: good_t}, [E(T, "txt", [P("Pw#Fake01"), P("NotThere#99")])])
    add("埋设值只差一个字符", "planted_missing", {T: good_t}, [E(T, "txt", [P("Pw#Fake0l")])])
    add("单文件超过 2MB", "size", {T: txt("Pw#Fake01") + b"x" * (CONV["max_file_bytes"] + 1)}, [E(T, "txt", [P("Pw#Fake01")])])
    add("目录合计超限", "size", {T: good_t, "y.txt": txt("Pw#Y")}, [E(T, "txt", [P("Pw#Fake01")]), E("y.txt", "txt", [P("Pw#Y")])],
        conv={"max_dir_bytes": 50})
    add("缺测试标记", "marker", {T: b"Pw#Fake01 without marker\n"}, [E(T, "txt", [P("Pw#Fake01")])])
    add("PDF xref 偏移错误", "pdf", {"r.pdf": pdf(bad_xref=True)}, [E("r.pdf", "pdf", [P("Vpn#Fake2024")])])
    add("PDF 缺 startxref", "pdf", {"r.pdf": pdf(no_startxref=True)}, [E("r.pdf", "pdf", [P("Vpn#Fake2024")])])
    add("docx 缺内容类型", "ooxml", {"r.docx": docx(drop_ct=True)}, [E("r.docx", "docx", [P("Fake@Pass01")])])
    add("docm 缺 vbaProject", "ooxml", {"r.docm": docx(macro=True)}, [E("r.docm", "docm", [P("Fake@Pass01")], features=["MACRO"])])
    add("xlsx 工作表部件缺失", "ooxml", {"r.xlsx": xlsx(drop_sheet=True)}, [E("r.xlsx", "xlsx", [P("Fake")])])
    add("pptx 有备注无 notesMaster", "ooxml", {"r.pptx": pptx(notes_master=False)}, [E("r.pptx", "pptx", [P("Note#Pw2024")])])
    add("zip CRC 错（deflate 数据损坏）", "zip", {"r.zip": corrupt_zip_crc(zbytes([("a.txt", txt("Zip#Crc01") * 20)]))},
        [E("r.zip", "zip", [P("Zip#Crc01")])])
    add("zip CRC 错（STORED 内容被改）", "zip", {"r.zip": stored_zip_crc_bad()}, [E("r.zip", "zip", [P("Zip#Crc01")])])
    add("未登记文件", "unlisted", {T: good_t, "extra.txt": good_t}, [E(T, "txt", [P("Pw#Fake01")])])
    add("图片缺 ocr_text", "ocr_text", {"p.png": png()}, [E("p.png", "png", [P("Img#1")], features=["OCR"])])
    add("图片埋设值不在 ocr_text", "planted_missing", {"p.png": png()}, [E("p.png", "png", [P("Img#1")], ocr_text=["别的文字 " + M])])
    add("PNG CRC 错", "image", {"p.png": png(bad_crc=True)}, [E("p.png", "png", [P("Img#1")], ocr_text=["Img#1 " + M])])
    add("ODF mimetype 被压缩", "odf", {"n.odt": odt(compress_mimetype=True)}, [E("n.odt", "odt", [P("11010519491231002X", "ID_NUMBER")], risks=["ID_NUMBER"])])
    add("实际是 docx 却登记为 pdf", "format", {"r.pdf": docx()},
        [E("r.pdf", "pdf", [P("Fake@Pass01")], features=["EXTENSION_MISMATCH"], extension_mismatch=True)])
    add("extension_mismatch 不成立", "feature", {"r.txt": good_t},
        [E("r.txt", "txt", [P("Pw#Fake01")], features=["EXTENSION_MISMATCH"], extension_mismatch=True, real_format="txt")])
    add("extension_mismatch 与真实格式不符", "format", {"r.pdf": docx()},
        [E("r.pdf", "pdf", [P("Fake@Pass01")], features=["EXTENSION_MISMATCH"], extension_mismatch=True, real_format="xlsx")])
    add("JSON 无法解析", "json", {"c.json": b'{"a": 1,, "m": "' + M.encode() + b'"}'}, [E("c.json", "json", [P("a")])])
    add("ipynb nbformat 不是 4", "json", {"n.ipynb": json.dumps({"nbformat": 3, "cells": [], "metadata": {}, "m": M}).encode()},
        [E("n.ipynb", "ipynb", [P("LCBNK")])])
    add("加密 zip 无口令", "unverifiable", {"z.zip": zipcrypto({"s.txt": txt("Crypt#Fake007")}, "pw")},
        [E("z.zip", "zip", [P("Crypt#Fake007")], features=["ARCHIVE", "ENCRYPTED"])])
    add("加密 zip 口令错误", "unverifiable", {"z.zip": zipcrypto({"s.txt": txt("Crypt#Fake007")}, "pw")},
        [E("z.zip", "zip", [P("Crypt#Fake007")], features=["ARCHIVE", "ENCRYPTED"], password="wrong")])
    add("加密 PDF 口令错误", "unverifiable", {"l.pdf": pdf_aes256()},
        [E("l.pdf", "pdf", [P("Aes256#Secret")], features=["ENCRYPTED"], password="bad")])
    # A1：加密私钥的口令解不开时，validate 必须按“加密内容无法解开”（password 类）报错，而不是静默通过
    add("PKCS#8 加密私钥无口令", "password", {"k.pem": K8_ENC.encode()},
        [E("k.pem", "key_pem", [P("-----BEGIN ENCRYPTED PRIVATE KEY-----", "private_key")], features=["ENCRYPTED"])])
    add("PKCS#8 加密私钥口令错误", "password", {"k.pem": K8_ENC.encode()},
        [E("k.pem", "key_pem", [P("-----BEGIN ENCRYPTED PRIVATE KEY-----", "private_key")], features=["ENCRYPTED"],
           password="Wrong#Pw01")])
    add("OpenSSH 加密私钥无口令", "password", {"k": SSH_ENC.encode()},
        [E("k", "key_openssh", [P("-----BEGIN OPENSSH PRIVATE KEY-----", "private_key")], features=["ENCRYPTED"])])
    add("OpenSSH 加密私钥口令错误", "password", {"k": SSH_ENC.encode()},
        [E("k", "key_openssh", [P("-----BEGIN OPENSSH PRIVATE KEY-----", "private_key")], features=["ENCRYPTED"],
           password="Wrong#Pw01")])
    add("加密文件缺标记（无候选口令）", "marker", {"z.zip": zipcrypto({"s.txt": txt("Crypt#Fake007")}, "pw")},
        [E("z.zip", "zip", [P("Crypt#Fake007")], features=["ARCHIVE", "ENCRYPTED"])])
    add("声明 ENCRYPTED 但未加密", "feature", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")], features=["ENCRYPTED"])])
    add("CFB 扇区链成环", "cfb", {"l.cfb": cfb({"S": (b"Cfb#X " + M.encode()).ljust(4096, b"\x00")}, break_chain=True)},
        [E("l.cfb", "cfb", [P("Cfb#X")])])
    add("SQLite 损坏", "sqlite", {"d.sqlite": sqlite_db()[:1024] + b"\x00" * 3072 + b"garbage" * 100},
        [E("d.sqlite", "sqlite", [P("Sql#Fake66")])])
    add("tgz 截断", "gzip", {"b.tgz": tgz({"a.txt": txt("Tar#1" * 500)})[:-30]}, [E("b.tgz", "tgz", [P("Tar#1")])])
    add("drawio 压缩内容损坏", "drawio", {"t.drawio": drawio(broken=True)}, [E("t.drawio", "drawio", [P("Comm#Fake")])])
    add("7z CRC 错", "7z", {"p.7z": sevenzip({"a.txt": txt("SevenZ#1")}, bad_crc=True)}, [E("p.7z", "7z", [P("SevenZ#1")])])
    bad_eml = eml().replace(b"Content-Transfer-Encoding: base64\r\n\r\n", b"Content-Transfer-Encoding: base64\r\n\r\n@@@", 1)
    add("eml base64 非法", "mime", {"m.eml": bad_eml}, [E("m.eml", "eml", [P("Db#Attach99")])])
    rtf_bad = rtf()[:-1]
    add("RTF 花括号不平衡", "rtf", {"m.rtf": rtf_bad}, [E("m.rtf", "rtf", [P("Rtf#Fake01")])])
    add("身份证校验位错误", "fictional", {T: txt("110101199001011234")},
        [E(T, "txt", [P("110101199001011234", "id_card")], risks=["bulk_pii_exposure"])])
    add("AWS 密钥不是官方示例值", "fictional", {T: txt("AKIAABCDEFGHIJKLMNOP Pw#Fake01")}, [E(T, "txt", [P("Pw#Fake01")])])
    add("不支持的格式未写进 gaps", "coverage", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")])])
    add("Windows 非法文件名", "path", {T: good_t}, [E(T, "txt", [P("Pw#Fake01")]), E("a:b.txt", "txt", [P("x")])])
    # ---- planted 的四个可选字段（attributes、fictional_grade、normalized、parts）
    add("planted.attributes 不是对象", "manifest_field", {T: good_t}, [E(T, "txt", [P("Pw#Fake01", attributes=["x"])])])
    add("planted.attributes 的值是嵌套对象", "manifest_field", {T: good_t},
        [E(T, "txt", [P("Pw#Fake01", attributes={"a": {"b": 1}})])])
    add("planted.fictional_grade 不是 A/B/C/N", "code", {T: good_t}, [E(T, "txt", [P("Pw#Fake01", fictional_grade="Z")])])
    add("fictional_grade 声明与检查器算出的不一致", "fictional_grade", {T: txt("192.0.2.10:443/tcp")},
        [E(T, "txt", [P("192.0.2.10:443/tcp", "service", fictional_grade="B")], risks=[])])
    add("planted.normalized 不是字符串", "manifest_field", {T: good_t}, [E(T, "txt", [P("Pw#Fake01", normalized=123)])])
    add("planted.parts 是空数组", "manifest_field", {T: good_t}, [E(T, "txt", [P("Pw#Fake01", parts=[])])])
    add("parts 有一段不在文件里", "planted_missing", {T: txt("192.0.2.20 | 8443/tcp")},
        [E(T, "txt", [P("192.0.2.20:9443/tcp", "service", normalized="192.0.2.20:9443/tcp",
                        parts=["192.0.2.20", "9443/tcp"])], risks=[])])
    # ---- 新类型的取值检查与默认拒绝
    add("service 的主机是公网地址", "fictional", {T: txt("8.8.8.8:53/udp")},
        [E(T, "txt", [P("8.8.8.8:53/udp", "service")], risks=[])])
    add("真实应用深链 weixin://", "fictional", {T: txt("weixin://dl/business/?t=1")},
        [E(T, "txt", [P("weixin://dl/business/?t=1", "url")], risks=[])])
    add("真实应用深链 alipays://", "fictional", {T: txt("alipays://platformapi/startapp")},
        [E(T, "txt", [P("alipays://platformapi/startapp", "url")], risks=[])])
    add("app_id 微信 AppID 格式无效", "fictional", {T: txt("wxZZ0123456789abcd")},
        [E(T, "txt", [P("wxZZ0123456789abcd", "app_id", normalized="wechat:wxZZ0123456789abcd")], risks=[])])
    add("app_id 包名的组织段是真实品牌", "fictional", {T: txt("com.tencent.mm")},
        [E(T, "txt", [P("com.tencent.mm", "app_id", normalized="android:com.tencent.mm")], risks=[])])
    add("vulnerability 年份越界", "fictional", {T: txt("CVE-2031-1234")},
        [E(T, "txt", [P("CVE-2031-1234", "vulnerability")], risks=[])])
    add("filing_number 缺省份简称", "fictional", {T: txt("ICP备12345678号")},
        [E(T, "txt", [P("ICP备12345678号", "filing_number", normalized="icp:ICP备12345678号")], risks=[])])
    add("mobile_device_id 的 IMEI 校验位错误", "fictional", {T: txt("490154203237519")},
        [E(T, "txt", [P("490154203237519", "mobile_device_id", normalized="imei:490154203237519")], risks=[])])
    add("webhook 的主机是真实平台", "fictional", {T: txt("https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=7e57a1b2-c3d4-4e5f-8a6b-0c1d2e3f4a5b")},
        [E(T, "txt", [P("https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=7e57a1b2-c3d4-4e5f-8a6b-0c1d2e3f4a5b", "webhook")],
           risks=["plaintext_credential"])])
    add("social_account 的 QQ 号位数越界", "fictional", {T: txt("qq:1234")},
        [E(T, "txt", [P("qq:1234", "social_account")], risks=[])])
    add("名称类缺虚构单位标记", "fictional", {T: txt("微信读书")}, [E(T, "txt", [P("微信读书", "mobile_app")], risks=[])])
    add("默认拒绝：类型没有登记检查器", "fictional", {T: txt("alien-value")},
        [E(T, "txt", [P("alien-value", "alien")], risks=[])], conv={"entity_types": list(ALL_ENTITY_TYPES) + ["alien"]})
    return C


def run_case(name, builder, cat, kw) -> Tuple[bool, str]:
    files, entries, top = builder()
    safe = "case_%08x" % (zlib.crc32(name.encode()) & 0xFFFFFFFF)
    d = build(safe, files, entries, top)
    conv = None
    if "conv" in kw:
        conv = copy.deepcopy(CONV)
        conv.update(kw["conv"])
    cov = cat == "coverage"
    rep = validate_dir(d, conv=conv, allow_incomplete=not cov)
    cats = sorted({p.category for p in rep.errors})
    hit = [p for p in rep.errors if p.category == cat or p.category == "nested_" + cat]
    if rep.ok:
        return False, "validate 竟然通过了"
    if not hit:
        return False, "未报出期望类别 %s（实际错误类别：%s）" % (cat, cats)
    # CLI 退出码也必须非零
    import contextlib
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        code = validate_main([str(d), "--quiet"] + ([] if cov else ["--allow-incomplete"])) if conv is None else 1
    if code == 0:
        return False, "CLI 退出码为 0"
    return True, hit[0].detail[:90]


def mutate_check(src: Path) -> int:
    """变异测试：把某个行业目录里每个 verify=true 的埋设值改成文件里不存在的值，
    validate 必须对每一个都报 planted_missing / planted / unverifiable（防止抽取器"过度生成"导致假阳性）。"""
    dst = OUT / "mutated" / src.name          # 目录名保持为行业名
    if dst.parent.exists():
        shutil.rmtree(dst.parent)
    shutil.copytree(src, dst)
    mp = dst / CONV["manifest_name"]
    man = json.loads(mp.read_text(encoding="utf-8"))
    expect = 0
    for e in man.get("files", []):
        for p in e.get("planted", []):
            if isinstance(p.get("value"), str) and p["value"] and not e["path"].startswith("notice/"):
                p["value"] = p["value"] + "\u2603未埋设"
                expect += 1
    mp.write_text(json.dumps(man, ensure_ascii=False, indent=2), encoding="utf-8")
    rep = validate_dir(dst, allow_incomplete=True, check_generator=False)
    got = sum(1 for p in rep.errors if p.category in ("planted_missing", "planted", "unverifiable") and "\u2603未埋设" in p.detail)
    print("变异测试：%s：变异 %d 个埋设值，validate 报出 %d 个" % (src, expect, got))
    return 0 if got == expect else 1


def main(argv=None) -> int:
    keep = argv and "--keep" in argv
    if argv and "--mutate" in argv:
        i = argv.index("--mutate")
        OUT.mkdir(parents=True, exist_ok=True)
        return mutate_check(Path(argv[i + 1]))
    try:
        sys.stdout.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
    except Exception:  # noqa: BLE001
        pass
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    fails = 0
    print("== 负面用例（每项都必须报错） ==")
    for name, b, cat, kw in cases():
        ok, info = run_case(name, b, cat, kw)
        fails += 0 if ok else 1
        print("%s %-28s 期望 %-16s %s" % ("PASS" if ok else "FAIL", name, cat, info))
    # 试口令的顺序：where / note 提到该文件（路径或文件名）的候选口令排在前面，其余保持原顺序
    from fmtkit import validate as VO
    cand3 = ["a", "b", "c"]
    for name, got, want in (
            ("按路径", VO._order_candidates(cand3, "k/x.pem", {"c": "用于打开 k/x.pem"}), ["c", "a", "b"]),
            ("按文件名", VO._order_candidates(cand3, "k/x.pem", {"b": "用于打开 x.pem", "c": "x.pem 的口令"}), ["b", "c", "a"]),
            ("无人提到", VO._order_candidates(cand3, "k/x.pem", {"a": "用于打开 y.pem"}), cand3),
            ("没有上下文", VO._order_candidates(cand3, "k/x.pem", None), cand3)):
        okk = got == want
        fails += 0 if okk else 1
        print("%s %-28s %s" % ("PASS" if okk else "FAIL", "试口令顺序：" + name, got))
    # --allow-unlisted 只降级为警告
    files, entries = {"x.txt": txt("Pw#Fake01"), "extra.txt": txt("x")}, [E("x.txt", "txt", [P("Pw#Fake01")])]
    d = build("case_allow_unlisted", files, entries)
    rep = validate_dir(d, allow_unlisted=True, allow_incomplete=True)
    ok = rep.ok and any(p.category == "unlisted" for p in rep.warnings)
    fails += 0 if ok else 1
    print("%s %-28s %s" % ("PASS" if ok else "FAIL", "--allow-unlisted 降级为警告", "ok=%s" % rep.ok))
    # 正确目录必须通过
    print()
    print("== 正面用例（必须全部通过） ==")
    files, entries = good_set()
    d = build("good", files, entries)
    rep = validate_dir(d, allow_incomplete=True)
    print(rep.render())
    if not rep.ok:
        fails += 1
        print("FAIL 正确目录未通过")
    else:
        man = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
        exp = sum(len(e["planted"]) for e in man["files"])
        if rep.planted_verified != exp:
            fails += 1
            print("FAIL 核验数 %d ≠ 期望 %d" % (rep.planted_verified, exp))
        else:
            print("PASS 正确目录通过，核验 %d 个埋设值" % exp)
    print()
    print("== 新类型与默认拒绝 ==")
    if rep.ok:
        n_graded = sum(rep.grades.values())
        ok = n_graded == exp and rep.grades.get("B", 0) >= 3 and rep.grades.get("C", 0) >= 1 and rep.grades.get("N", 0) >= 1
        fails += 0 if ok else 1
        print("%s %-28s 分级计数 %s（共 %d，应等于埋设值数 %d）" % ("PASS" if ok else "FAIL", "good 目录的分级统计", dict(sorted(rep.grades.items())), n_graded, exp))
    # 登记表与 ALL_ENTITY_TYPES 不一致 → validate 直接报内部错误
    from fmtkit import validate as VV
    saved = VV.ENTITY_CHECKS.pop("webhook")
    try:
        try:
            validate_dir(d, allow_incomplete=True)
            raised = False
        except RuntimeError as e:
            raised = "内部错误" in str(e)
    finally:
        VV.ENTITY_CHECKS["webhook"] = saved
    fails += 0 if raised else 1
    print("%s %-28s %s" % ("PASS" if raised else "FAIL", "登记表缺类型 → 内部错误", "RuntimeError" if raised else "没有报错"))
    # 正文里出现真实应用深链 scheme：警告（不是错误）
    files = {"x.txt": txt("请扫码打开 weixin://dl/business/?t=1 完成登录，口令 Pw#Fake01")}
    d = build("case_deeplink_body", files, [E("x.txt", "txt", [P("Pw#Fake01")])])
    rep = validate_dir(d, allow_incomplete=True)
    ok = rep.ok and any(p.category == "fictional" and "深链" in p.detail for p in rep.warnings)
    fails += 0 if ok else 1
    print("%s %-28s ok=%s" % ("PASS" if ok else "FAIL", "正文真实深链 → 警告", rep.ok))
    # 复合值：value 不在文本里、每个 part 在文本里时通过（已在 good 目录的 h/assets.txt 覆盖）；这里确认 --json 带分级统计
    js = rep.to_json()
    ok = isinstance(js.get("fictional_grades"), dict)
    fails += 0 if ok else 1
    print("%s %-28s %s" % ("PASS" if ok else "FAIL", "--json 含 fictional_grades", js.get("fictional_grades")))
    print()
    print("validate_check：%s（失败 %d 项）" % ("全部通过" if not fails else "有失败", fails))
    if not keep and not fails:
        shutil.rmtree(OUT, ignore_errors=True)
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
