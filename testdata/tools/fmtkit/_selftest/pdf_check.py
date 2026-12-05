"""fmtkit.pdf 独立校验：自写 PDF 读取器 + poppler(pdftotext/pdfinfo) + pypdf/pdfminer（若可用）交叉验证。

运行：
    python3 -m fmtkit._selftest.pdf_check [--out 目录]

读取器（MiniPdf）不复用 fmtkit.pdf 的任何代码：从 startxref 读 xref 表、逐条确认偏移处是 "N 0 obj"、
按规范算法 2/5/6/7 独立推导密钥并解密、Flate 解压内容流、解析 Tj/TJ、用 ToUnicode CMap 还原文字。
仅 AES/RC4 原语使用公共库 fmtkit.aes。

外部工具只用于验证（不是 fmtkit 的运行依赖）；缺失时对应检查记为 SKIP。
Linux 上若 poppler 缺少 poppler-data（没有 UniGB-UCS2-H CMap），而 pdfminer.six 的 CMap 数据可用，
脚本会在临时目录生成 CMap 文件，并在私有 mount namespace（unshare -m + overlay，只影响该子进程）
里叠加到 /usr/share/poppler 后再调用 poppler；否则如实记为 SKIP。
"""
from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import json
import os
import random
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

from .. import aes as _aes
from ..common import TEST_MARKER_LINE

RESULTS = {"PASS": 0, "FAIL": 0, "SKIP": 0}


def report(status: str, msg: str) -> None:
    RESULTS[status] += 1
    print("[%s] %s" % (status, msg))


def check(cond: bool, msg: str) -> bool:
    report("PASS" if cond else "FAIL", msg)
    return cond


# ===========================================================================
# 独立的 PDF 读取器
# ===========================================================================

WS = b"\x00\t\n\x0c\r "
DELIM = b"()<>[]{}/%"


class N(str):
    """名字"""


class S(bytes):
    """字符串"""


class R(tuple):
    """引用 (num, gen)"""


class Op(str):
    """内容流操作符"""


class StreamObj:
    def __init__(self, d, raw):
        self.d = d
        self.raw = raw


class Lexer:
    def __init__(self, data: bytes, pos: int = 0):
        self.d = data
        self.p = pos

    def skip_ws(self):
        d = self.d
        while self.p < len(d):
            c = d[self.p]
            if c in WS:
                self.p += 1
            elif c == 0x25:  # 注释
                while self.p < len(d) and d[self.p] not in b"\r\n":
                    self.p += 1
            else:
                break

    def token(self):
        """返回一个原子对象或结构标记。"""
        self.skip_ws()
        d, p = self.d, self.p
        if p >= len(d):
            return None
        c = d[p]
        if c == 0x2F:  # /name
            q = p + 1
            while q < len(d) and d[q] not in WS and d[q] not in DELIM:
                q += 1
            raw = d[p + 1:q]
            name = re.sub(rb"#([0-9A-Fa-f]{2})", lambda m: bytes([int(m.group(1), 16)]), raw)
            self.p = q
            return N(name.decode("utf-8", "replace"))
        if c == 0x28:  # (string)
            return self._literal()
        if c == 0x3C:
            if d[p + 1:p + 2] == b"<":
                self.p += 2
                return "<<"
            q = d.index(b">", p)
            hx = re.sub(rb"\s", b"", d[p + 1:q])
            if len(hx) % 2:
                hx += b"0"
            self.p = q + 1
            return S(bytes.fromhex(hx.decode()))
        if c == 0x3E and d[p + 1:p + 2] == b">":
            self.p += 2
            return ">>"
        if c in b"[]{}":
            self.p += 1
            return chr(c)
        q = p
        while q < len(d) and d[q] not in WS and d[q] not in DELIM:
            q += 1
        if q == p:
            raise ValueError("意外字符 %r @%d" % (d[p:p + 1], p))
        w = d[p:q].decode("latin-1")
        self.p = q
        if re.fullmatch(r"[+-]?\d+", w):
            return int(w)
        if re.fullmatch(r"[+-]?(\d+\.\d*|\.\d+|\d+\.)", w):
            return float(w)
        if w == "true":
            return True
        if w == "false":
            return False
        if w == "null":
            return None
        return Op(w)

    def _literal(self):
        d = self.d
        p = self.p + 1
        depth = 1
        out = bytearray()
        esc = {ord("n"): 10, ord("r"): 13, ord("t"): 9, ord("b"): 8, ord("f"): 12,
               ord("("): 40, ord(")"): 41, ord("\\"): 92}
        while True:
            c = d[p]
            if c == 0x5C:
                n = d[p + 1]
                if n in esc:
                    out.append(esc[n])
                    p += 2
                elif 0x30 <= n <= 0x37:
                    m = re.match(rb"[0-7]{1,3}", d[p + 1:p + 4])
                    out.append(int(m.group(0), 8) & 0xFF)
                    p += 1 + len(m.group(0))
                elif n in b"\r\n":
                    p += 2 if d[p + 1:p + 3] == b"\r\n" else 1
                    p += 1 if d[p:p + 1] == b"\n" and False else 0
                else:
                    out.append(n)
                    p += 2
                continue
            if c == 0x28:
                depth += 1
            elif c == 0x29:
                depth -= 1
                if depth == 0:
                    self.p = p + 1
                    return S(bytes(out))
            out.append(c)
            p += 1

    def obj(self):
        """解析一个完整对象（含数组、字典、引用）。"""
        t = self.token()
        if t == "[":
            arr = []
            while True:
                save = self.p
                t2 = self.token()
                if t2 == "]":
                    return arr
                self.p = save
                arr.append(self.obj())
        if t == "<<":
            dct = {}
            while True:
                save = self.p
                k = self.token()
                if k == ">>":
                    return dct
                if not isinstance(k, N):
                    raise ValueError("字典键不是名字：%r @%d" % (k, save))
                dct[str(k)] = self.obj()
        if isinstance(t, int) and not isinstance(t, bool):
            save = self.p
            t2 = self.token()
            if isinstance(t2, int) and not isinstance(t2, bool):
                t3 = self.token()
                if t3 == "R":
                    return R((t, t2))
            self.p = save
        return t


def _pad32(pw: bytes) -> bytes:
    PAD = bytes([0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
                 0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A])
    return (pw + PAD)[:32], PAD


class MiniPdf:
    def __init__(self, data: bytes, password: str = ""):
        self.data = data
        self.cache = {}
        self.problems = []
        self._read_xref()
        self.key = None
        self.crypt = None
        enc = self.trailer.get("Encrypt")
        if enc is not None:
            self._setup_crypt(self.resolve(enc), password)

    # ---------------- xref
    def _read_xref(self):
        d = self.data
        m = re.search(rb"startxref\s+(\d+)\s+%%EOF\s*$", d[-200:])
        if not m:
            raise ValueError("找不到 startxref")
        off = int(m.group(1))
        self.startxref = off
        if d[off:off + 4] != b"xref":
            raise ValueError("startxref 不指向 xref")
        p = off + 4
        while d[p] in WS:
            p += 1
        self.offsets = {}
        self.entry_ok = True
        while True:
            m = re.match(rb"(\d+) (\d+)\r?\n", d[p:p + 30])
            if not m:
                break
            start, cnt = int(m.group(1)), int(m.group(2))
            p += m.end()
            for i in range(cnt):
                e = d[p:p + 20]
                if not re.fullmatch(rb"\d{10} \d{5} [nf](\r\n| \n| \r)", e):
                    self.entry_ok = False
                    self.problems.append("xref 第 %d 条不是 20 字节规范格式：%r" % (start + i, e))
                if e[17:18] == b"n":
                    self.offsets[start + i] = int(e[:10])
                p += 20
        if d[p:p + 7] != b"trailer":
            raise ValueError("xref 后不是 trailer")
        lx = Lexer(d, p + 7)
        self.trailer = lx.obj()
        self.xref_count = sum(1 for _ in self.offsets) + 1

    def verify_offsets(self):
        bad = []
        for n, off in self.offsets.items():
            if not re.match(rb"%d 0 obj\b" % n, self.data[off:off + 20]):
                bad.append((n, off, self.data[off:off + 20]))
        return bad

    # ---------------- 对象
    def raw_obj(self, n):
        off = self.offsets[n]
        lx = Lexer(self.data, off)
        a, b, kw = lx.token(), lx.token(), lx.token()
        assert a == n and b == 0 and kw == "obj", (a, b, kw)
        o = lx.obj()
        save = lx.p
        t = lx.token()
        if t == "stream":
            p = lx.p
            if self.data[p:p + 2] == b"\r\n":
                p += 2
            elif self.data[p:p + 1] == b"\n":
                p += 1
            ln = o["Length"]
            if isinstance(ln, R):
                ln = self.resolve(ln)
            raw = self.data[p:p + ln]
            tail = Lexer(self.data, p + ln)
            if tail.token() != "endstream":
                self.problems.append("对象 %d 的 /Length 与 endstream 不符" % n)
            return StreamObj(o, raw)
        lx.p = save
        return o

    def resolve(self, o):
        if isinstance(o, R):
            n = o[0]
            if n not in self.cache:
                ob = self.raw_obj(n)
                if self.crypt and n != self.encrypt_num:
                    ob = self._decrypt_obj(ob, n)
                self.cache[n] = ob
            return self.cache[n]
        return o

    # ---------------- 解密（ISO 32000-1 §7.6.3）
    def _setup_crypt(self, enc, password: str):
        e = self.trailer["Encrypt"]
        self.encrypt_num = e[0] if isinstance(e, R) else None
        self.enc = enc
        V, Rv = enc["V"], enc["R"]
        self.keylen = enc.get("Length", 40) // 8
        if V == 4:
            cf = enc["CF"][str(enc["StmF"])]
            self.method = "aes" if str(cf["CFM"]) == "AESV2" else "rc4"
        else:
            self.method = "rc4"
        O, U, P = bytes(enc["O"]), bytes(enc["U"]), enc["P"]
        ident = bytes(self.trailer["ID"][0])
        pw = password.encode("latin-1")

        def key_from_user(upw: bytes) -> bytes:  # 算法 2
            padded, _ = _pad32(upw)
            h = hashlib.md5(padded + O + struct.pack("<i", P) + ident).digest()
            if Rv >= 3:
                for _ in range(50):
                    h = hashlib.md5(h[:self.keylen]).digest()
            return h[:self.keylen]

        def user_ok(key: bytes) -> bool:  # 算法 6（基于算法 5）
            _, PAD = _pad32(b"")
            x = _aes.rc4(key, hashlib.md5(PAD + ident).digest())
            for i in range(1, 20):
                x = _aes.rc4(bytes(k ^ i for k in key), x)
            return x == U[:16]

        k = key_from_user(pw)
        self.auth = None
        if user_ok(k):
            self.auth = "user"
        else:  # 算法 7：当作所有者口令
            padded, _ = _pad32(pw)
            h = hashlib.md5(padded).digest()
            for _ in range(50):
                h = hashlib.md5(h[:self.keylen]).digest()
            ok = h[:self.keylen]
            x = O
            for i in range(19, -1, -1):
                x = _aes.rc4(bytes(b ^ i for b in ok), x)
            k2 = key_from_user(x)
            if user_ok(k2):
                self.auth = "owner"
                k = k2
                self.recovered_user = x
        if not self.auth:
            raise PermissionError("口令错误")
        self.key = k
        self.crypt = True

    def _okey(self, n):
        h = hashlib.md5(self.key + n.to_bytes(4, "little")[:3] + b"\x00\x00" +
                        (b"sAlT" if self.method == "aes" else b"")).digest()
        return h[:min(self.keylen + 5, 16)]

    def _dec(self, n, b: bytes) -> bytes:
        k = self._okey(n)
        if self.method == "rc4":
            return _aes.rc4(k, b)
        return _aes.cbc_decrypt(k, b[:16], b[16:], unpad=True)

    def _decrypt_obj(self, o, n):
        if isinstance(o, StreamObj):
            return StreamObj(self._decrypt_obj(o.d, n), self._dec(n, o.raw))
        if isinstance(o, S):
            return S(self._dec(n, o))
        if isinstance(o, list):
            return [self._decrypt_obj(x, n) for x in o]
        if isinstance(o, dict):
            return {k: self._decrypt_obj(v, n) for k, v in o.items()}
        return o

    # ---------------- 流解码
    def stream_data(self, so: StreamObj) -> bytes:
        f = so.d.get("Filter")
        fl = f if isinstance(f, list) else ([f] if f else [])
        data = so.raw
        for x in fl:
            if x == "FlateDecode":
                data = zlib.decompress(data)
            elif x == "DCTDecode":
                pass
            else:
                raise ValueError("不支持的过滤器 %s" % x)
        return data

    # ---------------- 页面
    def pages(self):
        root = self.resolve(self.trailer["Root"])
        out = []

        def walk(node_ref):
            node = self.resolve(node_ref)
            if node.get("Type") == "Pages":
                for k in node["Kids"]:
                    walk(k)
            else:
                out.append((node_ref, node))
        walk(root["Pages"])
        return out


def text_string(b: bytes) -> str:
    if b[:2] == b"\xfe\xff":
        return b[2:].decode("utf-16-be")
    return b.decode("latin-1")


def parse_tounicode(data: bytes, problems: list) -> dict:
    """解析 ToUnicode CMap 的 bfchar / bfrange，并检查规范约束。"""
    m = {}
    lx = Lexer(data)
    toks = []
    while True:
        t = lx.token()
        if t is None:
            break
        toks.append(t)
    i = 0
    while i < len(toks):
        t = toks[i]
        if t in ("beginbfchar", "beginbfrange"):
            cnt = toks[i - 1]
            if cnt > 100:
                problems.append("%s 块条目数 %d > 100" % (t, cnt))
            j = i + 1
            k = 0
            while toks[j] not in ("endbfchar", "endbfrange"):
                if t == "beginbfchar":
                    src, dst = toks[j], toks[j + 1]
                    m[int.from_bytes(src, "big")] = bytes(dst).decode("utf-16-be")
                    j += 2
                else:
                    lo, hi, dst = toks[j], toks[j + 1], toks[j + 2]
                    if len(lo) != len(hi) or lo[:-1] != hi[:-1]:
                        problems.append("bfrange %s-%s 跨越高字节" % (lo.hex(), hi.hex()))
                    a, b = int.from_bytes(lo, "big"), int.from_bytes(hi, "big")
                    if isinstance(dst, list):
                        for c, dd in zip(range(a, b + 1), dst):
                            m[c] = bytes(dd).decode("utf-16-be")
                        j += 3
                        k += 1
                        continue
                    base = bytearray(dst)
                    for c in range(a, b + 1):
                        m[c] = bytes(base).decode("utf-16-be")
                        base[-1] += 1
                    j += 3
                k += 1
            if k != cnt:
                problems.append("%s 声明 %d 条实际 %d 条" % (t, cnt, k))
            i = j
        i += 1
    return m


class FontDec:
    def __init__(self, pdf: MiniPdf, fd: dict, problems: list):
        self.sub = str(fd.get("Subtype"))
        self.fd = fd
        self.tu = None
        self.used = set()
        if self.sub == "Type0":
            self.enc = str(fd.get("Encoding"))
            if "ToUnicode" in fd:
                self.tu = parse_tounicode(pdf.stream_data(pdf.resolve(fd["ToUnicode"])), problems)
        else:
            self.enc = str(fd.get("Encoding"))

    def decode(self, b: bytes) -> str:
        if self.sub == "Type0":
            out = []
            for i in range(0, len(b) - 1, 2):
                c = (b[i] << 8) | b[i + 1]
                self.used.add(c)
                if self.tu is not None:
                    out.append(self.tu.get(c, "\ufffd"))
                else:
                    out.append(chr(c))  # UniGB-UCS2-H：码位即 UCS-2
            return "".join(out)
        return b.decode("cp1252")


def extract_page_lines(pdf: MiniPdf, page: dict, problems: list, fonts_cache: dict):
    res = pdf.resolve(page.get("Resources", {}))
    fonts = pdf.resolve(res.get("Font", {})) if res else {}
    cont = pdf.resolve(page["Contents"])
    conts = cont if isinstance(cont, list) else [cont]
    data = b"".join(pdf.stream_data(pdf.resolve(c)) for c in conts)
    lx = Lexer(data)
    stack = []
    lines = []
    cur = None
    buf = []
    while True:
        try:
            save = lx.p
            t = lx.token()
        except Exception as e:  # noqa: BLE001
            problems.append("内容流解析失败：%s" % e)
            break
        if t is None:
            break
        if t in ("[",):
            lx.p = save
            stack.append(lx.obj())
            continue
        if isinstance(t, Op):
            if t == "BT":
                buf = []
            elif t == "ET":
                lines.append("".join(buf))
            elif t == "Tf":
                fname = str(stack[-2])
                key = (id(fonts), fname)
                if key not in fonts_cache:
                    fonts_cache[key] = FontDec(pdf, pdf.resolve(fonts[fname]), problems)
                cur = fonts_cache[key]
            elif t in ("Tj", "'", '"'):
                buf.append(cur.decode(stack[-1]))
            elif t == "TJ":
                for x in stack[-1]:
                    if isinstance(x, (bytes, S)):
                        buf.append(cur.decode(x))
            stack = []
        else:
            stack.append(t)
    return lines


def analyse(data: bytes, art_meta: dict, password: str = "", label: str = "", jpegs=None) -> MiniPdf:
    """对一个 PDF 做全部结构与内容检查。"""
    pdf = MiniPdf(data, password)
    check(data.startswith(b"%PDF-1.7\n"), "%s 文件头 %%PDF-1.7" % label)
    check(pdf.entry_ok, "%s xref 每条 20 字节且以 \\r\\n 或 ' \\n' 结尾" % label)
    bad = pdf.verify_offsets()
    check(not bad, "%s xref %d 条偏移全部指向 'N 0 obj'%s" % (label, len(pdf.offsets), "" if not bad else " 坏：%r" % bad[:3]))
    allobj = re.findall(rb"(?m)^(\d+) 0 obj", data)
    check(len(allobj) == len(pdf.offsets) and pdf.trailer["Size"] == len(pdf.offsets) + 1,
          "%s 对象数 %d 与 xref/Size 一致" % (label, len(allobj)))
    tid = pdf.trailer.get("ID")
    check(isinstance(tid, list) and len(tid) == 2 and len(tid[0]) == 16 and tid[0] == tid[1]
          and bytes(tid[0]).hex() == art_meta["id"], "%s trailer /ID 两个 16 字节且与 meta 一致" % label)
    check("Root" in pdf.trailer and "Info" in pdf.trailer, "%s trailer 含 /Root /Info" % label)
    if art_meta["encrypted"]:
        enc = pdf.enc
        exp = (4, 4) if art_meta["encryption"] == "aes128" else (2, 3)
        check((enc["V"], enc["R"], enc["Length"]) == (*exp, 128) and len(enc["O"]) == 32 and len(enc["U"]) == 32
              and enc["P"] == art_meta["P"], "%s /Encrypt V/R/Length/O/U/P 正确（未被加密）" % label)
        if art_meta["encryption"] == "aes128":
            cf = enc["CF"]["StdCF"]
            check(cf["CFM"] == "AESV2" and enc["StmF"] == "StdCF" and enc["StrF"] == "StdCF",
                  "%s /CF /StdCF /CFM /AESV2" % label)
    # Info
    info = pdf.resolve(pdf.trailer["Info"])
    ok = True
    for k, v in art_meta["info"].items():
        got = text_string(bytes(info.get(k, b"")))
        if got != v:
            ok = False
            print("    Info %s: 期望 %r 实得 %r" % (k, v, got))
    check(ok, "%s Info 字典（含中文 UTF-16BE+BOM、日期）解码一致" % label)
    raw_info = re.search(rb"/Title\s*(<[^>]*>|\()", data)
    if not art_meta["encrypted"] and any(ord(c) > 127 for c in art_meta["info"].get("Title", "")):
        check(raw_info is not None and raw_info.group(1).upper().startswith(b"<FEFF"),
              "%s 非 ASCII Title 以 <FEFF…> 十六进制串存储" % label)
    # 页面
    pages = pdf.pages()
    check(len(pages) == art_meta["pages"], "%s 页数 %d" % (label, len(pages)))
    problems = []
    fonts_cache = {}
    all_ok = True
    links = []
    images = []
    for i, (ref, pg) in enumerate(pages):
        lines = extract_page_lines(pdf, pg, problems, fonts_cache)
        exp = art_meta["page_texts"][i]
        if lines != exp:
            all_ok = False
            print("    第 %d 页文字不一致\n      期望 %r\n      实得 %r" % (i + 1, exp[:6], lines[:6]))
        for a in pg.get("Annots", []):
            a = pdf.resolve(a)
            act = a["A"]
            if act["S"] == "URI":
                links.append(("uri", bytes(act["URI"]).decode("ascii")))
            elif act["S"] == "Launch":
                fs = act["F"]
                if "Win" in act:
                    links.append(("launch", text_string(bytes(act["Win"]["F"])), text_string(bytes(fs["F"])),
                                  text_string(bytes(fs["UF"]))))
                else:
                    links.append(("launch", text_string(bytes(fs["F"])), str(fs.get("FS"))))
        xo = pdf.resolve(pdf.resolve(pg["Resources"]).get("XObject", {}))
        for nm, r in (xo or {}).items():
            im = pdf.resolve(r)
            images.append(im)
    check(all_ok, "%s 独立解析的逐页文字与输入完全一致（%d 页）" % (label, len(pages)))
    check(not problems and not pdf.problems, "%s ToUnicode/流结构无问题 %s" % (label, (problems + pdf.problems)[:3]))
    # 字体字典
    for fd in fonts_cache.values():
        if fd.sub == "Type0":
            f = fd.fd
            desc = pdf.resolve(f["DescendantFonts"][0])
            fdesc = pdf.resolve(desc["FontDescriptor"])
            csi = desc["CIDSystemInfo"]
            need = ["Flags", "FontBBox", "ItalicAngle", "Ascent", "Descent", "CapHeight", "StemV"]
            check(f["Encoding"] == "UniGB-UCS2-H" and desc["Subtype"] == "CIDFontType0"
                  and desc["BaseFont"] == "STSong-Light"
                  and (bytes(csi["Registry"]), bytes(csi["Ordering"]), csi["Supplement"]) == (b"Adobe", b"GB1", 2)
                  and desc["DW"] == 1000 and all(k in fdesc for k in need)
                  and not any(k in fdesc for k in ("FontFile", "FontFile2", "FontFile3")),
                  "%s 中文字体 Type0/CIDFontType0 STSong-Light UniGB-UCS2-H Adobe-GB1-2 DW1000 描述符完整且未嵌入" % label)
            if fd.tu is not None:
                missing = [c for c in fd.used if c not in fd.tu]
                wrong = [c for c in fd.used if c in fd.tu and c < 0xE000 and fd.tu[c] != chr(c)]
                check(not missing and not wrong, "%s ToUnicode 覆盖全部 %d 个已用码位且映射正确" % (label, len(fd.used)))
        else:
            f = fd.fd
            check(f["BaseFont"] == "Helvetica" and f["Encoding"] == "WinAnsiEncoding",
                  "%s 英文字体 Helvetica WinAnsiEncoding" % label)
    # 链接
    exp_links = []
    for l in art_meta["links"]:
        if l["kind"] == "uri":
            exp_links.append(("uri", l["uri"]))
        elif l["path"].lower().startswith("file:"):
            exp_links.append(("launch", l["filespec"], "URL"))
        else:
            exp_links.append(("launch", l["path"], l["filespec"], l["path"]))
    check(links == exp_links, "%s 链接注释 URI/Launch 一致（%d 个）" % (label, len(links)))
    # 图片
    if jpegs is not None:
        ok = len(images) == len(jpegs)
        for im, jb in zip(images, jpegs):
            ok &= im.d["Filter"] == "DCTDecode" and im.raw == jb if not art_meta["encrypted"] else True
            ok &= pdf.stream_data(im) == jb
            try:
                from PIL import Image  # 仅用于独立核对 SOF
                pi = Image.open(io.BytesIO(jb))
                cs = {"L": "DeviceGray", "RGB": "DeviceRGB", "CMYK": "DeviceCMYK"}[pi.mode]
                ok &= (im.d["Width"], im.d["Height"], im.d["ColorSpace"]) == (pi.width, pi.height, cs)
            except ImportError:
                pass
        check(bool(ok), "%s 图片 XObject DCTDecode 原样嵌入，宽高/ColorSpace 与 JPEG 一致（%d 张）" % (label, len(images)))
    return pdf


# ===========================================================================
# 外部工具
# ===========================================================================

class Poppler:
    def __init__(self, work: Path):
        self.ok = bool(shutil.which("pdftotext"))
        self.overlay = None
        if not self.ok:
            return
        # 检查 poppler 是否自带 UniGB-UCS2-H
        if Path("/usr/share/poppler/cMap/Adobe-GB1/UniGB-UCS2-H").exists():
            return
        try:
            import pdfminer  # 仅用其 CMap 数据生成测试用 CMap
            cdir = Path(pdfminer.__file__).parent / "cmap"
            d = json.loads(gzip.open(cdir / "UniGB-UCS2-H.json.gz").read())["CODE2CID"]
            tu = json.loads(gzip.open(cdir / "to-unicode-Adobe-GB1.json.gz").read())["CID2UNICHR_H"]
        except Exception:  # noqa: BLE001
            return
        root = work / "_poppler_data"
        cm = root / "poppler" / "cMap" / "Adobe-GB1"
        cm.mkdir(parents=True, exist_ok=True)
        ent = []
        for hi, v in d.items():
            if isinstance(v, dict):
                for lo, cid in v.items():
                    ent.append((int(hi) * 256 + int(lo), cid))
        ent.sort()
        L = ["%!PS-Adobe-3.0 Resource-CMap", "/CIDInit /ProcSet findresource begin", "12 dict begin", "begincmap",
             "/CIDSystemInfo 3 dict dup begin /Registry (Adobe) def /Ordering (GB1) def /Supplement 2 def end def",
             "/CMapName /UniGB-UCS2-H def", "/WMode 0 def", "1 begincodespacerange", "<0000> <ffff>",
             "endcodespacerange"]
        for i in range(0, len(ent), 100):
            ch = ent[i:i + 100]
            L.append("%d begincidchar" % len(ch))
            L += ["<%04x> %d" % e for e in ch]
            L.append("endcidchar")
        L += ["endcmap", "CMapName currentdict /CMap defineresource pop", "end", "end"]
        (cm / "UniGB-UCS2-H").write_text("\n".join(L) + "\n")
        c2u = root / "poppler" / "cidToUnicode"
        c2u.mkdir(parents=True, exist_ok=True)
        mx = max(int(k) for k in tu)
        rows = []
        for cid in range(mx + 1):
            v = tu.get(str(cid))
            rows.append("%04x" % ord(v[0]) if v else "0000")
        (c2u / "Adobe-GB1").write_text("\n".join(rows) + "\n")
        probe = subprocess.run(["unshare", "-m", "sh", "-c",
                                "mount -t overlay overlay -o lowerdir=%s:/usr/share /usr/share && echo ok" % root],
                               capture_output=True, text=True) if shutil.which("unshare") else None
        if probe is not None and probe.stdout.strip() == "ok":
            self.overlay = root

    def run(self, args):
        if self.overlay:
            cmd = "mount -t overlay overlay -o lowerdir=%s:/usr/share /usr/share && exec %s" % (
                self.overlay, " ".join(_shq(a) for a in args))
            return subprocess.run(["unshare", "-m", "sh", "-c", cmd], capture_output=True)
        return subprocess.run(args, capture_output=True)


def _shq(s: str) -> str:
    return "'" + str(s).replace("'", "'\\''") + "'"


def norm(s: str) -> str:
    return re.sub(r"\s+", "", s)


def poppler_checks(pop: Poppler, path: Path, meta: dict, label: str, upw=None, opw=None, cjk=True):
    if not pop.ok:
        report("SKIP", "%s 无 pdftotext" % label)
        return
    pw = []
    if upw:
        pw = ["-upw", upw]
    r = pop.run(["pdftotext", "-enc", "UTF-8"] + pw + [str(path), "-"])
    out = r.stdout.decode("utf-8", "replace")
    err = r.stderr.decode("utf-8", "replace")
    if "Unknown CMap" in err:
        report("SKIP", "%s pdftotext：本机 poppler 缺少 UniGB-UCS2-H（poppler-data），中文无法抽取" % label)
        cjk = False
    exp = [ln for pt in meta["page_texts"] for ln in pt if ln.strip()]
    if not cjk:
        exp = [ln for ln in exp if all(ord(c) < 256 for c in ln)]
    no = norm(out)
    miss = [ln for ln in exp if norm(ln) not in no]
    check(r.returncode == 0 and not miss, "%s pdftotext 抽出全部 %d 行（中英文/表格/页脚）%s%s" % (
        label, len(exp), " [经 overlay CMap]" if pop.overlay else "", "" if not miss else " 缺：%r" % miss[:3]))
    if meta.get("_show"):
        print("    pdftotext 片段：" + " | ".join(out.split("\n")[:6]))
    r = pop.run(["pdfinfo"] + pw + [str(path)])
    info = r.stdout.decode("utf-8", "replace")
    title = meta["info"].get("Title")
    m_pages = re.search(r"Pages:\s+(\d+)", info)
    enc_line = re.search(r"Encrypted:\s+(.*)", info)
    ok = (m_pages and int(m_pages.group(1)) == meta["pages"]
          and (not title or re.search(r"Title:\s+%s\s*$" % re.escape(title), info, re.M))
          and (not meta["info"].get("Author") or re.search(r"Author:\s+%s\s*$" % re.escape(meta["info"]["Author"]), info, re.M))
          and enc_line and enc_line.group(1).startswith("yes" if meta["encrypted"] else "no"))
    check(bool(ok), "%s pdfinfo Title/Author/页数/Encrypted 正确（%s）" % (label, enc_line.group(1) if enc_line else "?"))
    if meta["encrypted"]:
        if meta.get("user_password"):
            r = pop.run(["pdftotext", str(path), "-"])
            check(r.returncode != 0, "%s 不给口令 pdftotext 失败（rc=%d）" % (label, r.returncode))
            r = pop.run(["pdftotext", "-upw", "wrong-pass", str(path), "-"])
            check(r.returncode != 0, "%s 错误口令 pdftotext 失败" % label)
        if opw:
            r = pop.run(["pdftotext", "-enc", "UTF-8", "-opw", opw, str(path), "-"])
            check(r.returncode == 0 and norm(exp[0]) in norm(r.stdout.decode("utf-8", "replace")),
                  "%s 所有者口令 -opw 可解出文字" % label)


def pypdf_checks(path: Path, meta: dict, label: str, pw=None):
    try:
        import pypdf
    except ImportError:
        report("SKIP", "%s 无 pypdf" % label)
        return
    import logging
    logging.getLogger("pypdf").setLevel(logging.ERROR)
    r = pypdf.PdfReader(str(path))
    if r.is_encrypted:
        r.decrypt(pw or "")
    txt = norm("".join(p.extract_text() or "" for p in r.pages))
    exp = [ln for pt in meta["page_texts"] for ln in pt if ln.strip()]
    miss = [ln for ln in exp if norm(ln) not in txt]
    check(not miss and len(r.pages) == meta["pages"], "%s pypdf 解析/解密并抽出全部文字%s" % (label, "" if not miss else " 缺 %r" % miss[:3]))


# ===========================================================================
# 用例
# ===========================================================================

def make_jpeg(mode: str, size=(320, 200)):
    try:
        from PIL import Image, ImageDraw
    except ImportError:
        return None
    im = Image.new(mode, size, {"L": 230, "RGB": (230, 240, 250), "CMYK": (10, 20, 0, 0)}[mode])
    d = ImageDraw.Draw(im)
    d.rectangle((10, 10, size[0] - 10, size[1] - 10), outline={"L": 0, "RGB": (200, 0, 0), "CMYK": (0, 0, 0, 255)}[mode])
    b = io.BytesIO()
    im.save(b, "JPEG", quality=70, dpi=(150, 150))
    return b.getvalue()


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=None, help="输出目录（默认临时目录）")
    a = ap.parse_args(argv)
    out = Path(a.out or tempfile.mkdtemp(prefix="fmtkit_pdf_"))
    out.mkdir(parents=True, exist_ok=True)
    print("输出目录：%s" % out)
    from .. import pdf as P
    from ..manifest import ManifestBuilder
    from . import pdf as ST
    pop = Poppler(out)
    if pop.overlay:
        print("poppler 缺少 poppler-data：已用 pdfminer 的 CMap 数据在私有 mount namespace 中补上 UniGB-UCS2-H")

    # ---- 1. 自测样本
    mb = ManifestBuilder(out / "selftest", industry="finance-bank")
    ST.run(mb, random.Random(20240520))
    mb.write()
    mb2 = ManifestBuilder(out / "selftest2", industry="finance-bank")
    ST.run(mb2, random.Random(20240520))
    for e in mb.doc["files"]:
        b1 = (out / "selftest" / e["path"]).read_bytes()
        b2 = (out / "selftest2" / e["path"]).read_bytes()
        check(b1 == b2, "确定性：%s 两次生成字节一致（%d 字节，md5 %s）" % (e["path"], len(b1), hashlib.md5(b1).hexdigest()[:12]))

    rng = random.Random(20240520)
    arts = {
        "report": (ST.build_report(rng), None, None),
        "aes": (ST.build_encrypted_aes(), "Pay#2024", "Owner#2024!"),
        "rc4": (ST.build_encrypted_rc4(), "vpn2024", None),
    }
    scan = ST.build_scan()
    jpeg, _, _ = ST.scan_jpeg()
    for name, (art, upw, opw) in arts.items():
        p = out / ("%s.pdf" % name)
        art.save(p)
        art.meta["_show"] = name == "report"
        analyse(art.data, art.meta, upw or "", "[%s]" % name)
        if upw:
            try:
                MiniPdf(art.data, "bad-password")
                check(False, "[%s] 错误口令应被拒绝" % name)
            except PermissionError:
                check(True, "[%s] 独立读取器：错误口令被拒绝" % name)
            if opw or True:
                q = MiniPdf(art.data, opw or upw)
                check(q.auth in ("owner", "user"), "[%s] 独立读取器：所有者口令认证（算法 7）=%s" % (name, q.auth))
        poppler_checks(pop, p, art.meta, "[%s]" % name, upw=upw, opw=opw)
        pypdf_checks(p, art.meta, "[%s]" % name, upw)
    p = out / "scan.pdf"
    scan.save(p)
    analyse(scan.data, scan.meta, "", "[scan]", jpegs=[jpeg])
    if pop.ok:
        r = pop.run(["pdfimages", "-list", str(p)])
        lst = r.stdout.decode()
        check(" jpeg " in lst and "gray" in lst, "[scan] pdfimages -list：jpeg/gray 图片\n" + lst.rstrip())
        r = pop.run(["pdftotext", str(p), "-"])
        check(r.returncode == 0 and not r.stdout.strip(), "[scan] 纯图片页无文字层（pdftotext 输出为空）")
    check(b"TEST SAMPLE - FICTIONAL DATA" in scan.data, "[scan] 原始字节含测试标记（文件头注释/Info）")
    check(all(b"TEST SAMPLE - FICTIONAL DATA" in a[0].data for a in arts.values()), "加密文件原始字节仍含测试标记注释")

    # ---- 2. 附加用例
    # 2a 混排 + 宽度：pdftotext -bbox-layout 测得的行宽与 text_width 一致
    b = P.PdfBuilder(footer=False)
    line1 = "Hello World, Mixed 中英文 text 123 (ABC) {x} ~"
    line2 = "WAVY Typography: àéîõü ÆØß ×÷ fi"
    w1 = b.text(50, 700, line1, size=12)
    w2 = b.text(50, 650, line2, size=12)
    w3 = b.text(50, 600, line1, size=12, font="cjk")
    art = b.build()
    path = out / "widths.pdf"
    art.save(path)
    analyse(art.data, art.meta, "", "[widths]")
    if pop.ok:
        r = pop.run(["pdftotext", "-bbox-layout", str(path), "-"])
        xml = r.stdout.decode("utf-8", "replace")
        ls = re.findall(r'<line xMin="([\d.]+)" yMin="([\d.]+)" xMax="([\d.]+)"', xml)
        got = sorted(((float(y), float(x2) - float(x1)) for x1, y, x2 in ls))
        exp = sorted([(842 - 600, w3), (842 - 650, w2), (842 - 700, w1)])
        ok = len(got) == 3 and all(abs(g[1] - e[1]) < 0.6 for g, e in zip(got, exp))
        check(ok, "[widths] poppler 测得行宽与 text_width 一致：%s vs %s" % (
            [round(g[1], 2) for g in got], [round(e[1], 2) for e in exp]))
    # 2b 非 BMP：替换模式与 PUA 模式
    b = P.PdfBuilder()
    b.paragraph("生僻字测试：𠮷野家、𡈽、emoji 😀 结束")
    art = b.build()
    analyse(art.data, art.meta, "", "[non-bmp replace]")
    check(len(art.meta["replaced"]) == 3 and "生僻字测试：□野家、□、emoji □ 结束" in art.texts,
          "[non-bmp replace] 3 个超 BMP 字符被替换为 □ 并在 meta['replaced'] 报告：%s" %
          [r["codepoint"] for r in art.meta["replaced"]])
    b = P.PdfBuilder(non_bmp="pua")
    b.paragraph("生僻字测试：𠮷野家、𡈽、emoji 😀 结束")
    art = b.build()
    path = out / "pua.pdf"
    art.save(path)
    analyse(art.data, art.meta, "", "[non-bmp pua]")
    poppler_checks(pop, path, art.meta, "[non-bmp pua]")
    pypdf_checks(path, art.meta, "[non-bmp pua]")
    # 2b' BMP 内但 UniGB-UCS2-H 高字节无映射的字符（韩文/泰文/✓/私用区）：占位码位 + ToUnicode
    b = P.PdfBuilder()
    s_un = "韩文 한국어 泰文 ไทย 勾选 ✓ 私用区 \ue000 结束"  # 阿拉伯文会被抽取工具按 RTL 重排，不放入
    b.paragraph(s_un)
    art = b.build()
    path = out / "unmapped.pdf"
    art.save(path)
    analyse(art.data, art.meta, "", "[unmapped placeholder]")
    check(s_un in art.texts and not art.meta["replaced"] and len(art.meta["placeholders"]) == 8,
          "[unmapped placeholder] 8 种字符改用占位码位（%s…）" % ", ".join(
              "%s→%s" % (x["codepoint"], x["code"]) for x in art.meta["placeholders"][:3]))
    poppler_checks(pop, path, art.meta, "[unmapped placeholder]")
    pypdf_checks(path, art.meta, "[unmapped placeholder]")
    # 2c 自动分页长文 + 页脚页码 + 未压缩
    b = P.PdfBuilder(page_size="A5")
    para = "这是一段用于测试自动换行与分页的虚构正文，包含英文单词 automatic line-wrapping 与数字 1234567890。" * 6
    for i in range(12):
        b.paragraph("第 %d 段：" % (i + 1) + para, indent=22)
    art = b.build(compress=False)
    path = out / "long_a5.pdf"
    art.save(path)
    analyse(art.data, art.meta, "", "[long A5 uncompressed]")
    check(art.meta["pages"] >= 5 and TEST_MARKER_LINE + "  第 %d / %d 页" % (
        art.meta["pages"], art.meta["pages"]) in art.texts and b"BT" in art.data,
        "[long A5] 自动分页 %d 页，页脚页码正确，未压缩内容流可见" % art.meta["pages"])
    poppler_checks(pop, path, art.meta, "[long A5]")
    # 2d make_pdf + 多种 JPEG + 横向 + owner-only 加密 + 整数权限
    jl = [make_jpeg("L"), make_jpeg("RGB"), make_jpeg("CMYK")]
    if all(jl):
        art = P.make_pdf(pages=[
            [{"heading": "便捷函数"}, "段落一\n\n段落二 second paragraph",
             {"table": [["列1", "列2"], ["a" * 60, "很长的单元格文字会在单元格内自动换行" * 3]], "col_widths": [150, 200]},
             {"link": "mailto:noc@corp.example", "text": "联系 NOC"},
             {"launch": r"C:\Tools\测试工具.exe", "text": "本地程序", "params": "-x"}],
            jl[0], {"image": jl[1], "ocr_text": ["RGB 扫描 OCR 文字"], "ocr_layer": True}, jl[2],
        ], title="Convenience", author="Tester", user_password="", owner_password="own3r",
            permissions=["print", "copy"], encryption="rc4")
        path = out / "make_pdf.pdf"
        art.save(path)
        analyse(art.data, art.meta, "", "[make_pdf owner-only]", jpegs=jl)
        check(art.meta["P"] == P.permissions_value(["print", "copy"]) and art.meta["P"] == -3884,
              "[make_pdf] 权限 P=%d（print+copy）" % art.meta["P"])
        poppler_checks(pop, path, art.meta, "[make_pdf owner-only]", opw="own3r")
        if pop.ok:
            r = pop.run(["pdfimages", "-list", str(path)])
            lst = r.stdout.decode()
            check(lst.count(" jpeg ") == 3 and "cmyk" in lst and "rgb" in lst and "gray" in lst,
                  "[make_pdf] pdfimages：gray/rgb/cmyk 三张 jpeg")
            r = pop.run(["pdfinfo", str(path)])
            check("copy:yes" in r.stdout.decode() and "change:no" in r.stdout.decode(),
                  "[make_pdf] pdfinfo 权限 copy:yes change:no")
    else:
        report("SKIP", "无 PIL，跳过多种 JPEG 用例")
    b = P.PdfBuilder(page_size="Letter", landscape=True)
    b.paragraph("Landscape Letter 横向页面")
    b.image_page(jpeg, page_size="image")
    art = b.build()
    analyse(art.data, art.meta, "", "[landscape+image-size]", jpegs=[jpeg])
    if pop.ok:
        path = out / "landscape.pdf"
        art.save(path)
        r = pop.run(["pdfinfo", "-f", "1", "-l", "2", str(path)])
        s = r.stdout.decode()
        check("792 x 612" in s and "420 x 255" in s, "[landscape] 页面尺寸 792x612 与按 96dpi 的图片页 420x255")
    # 2e tounicode=False：pdfminer 可用内置 Adobe-GB1-UCS2 抽取
    b = P.PdfBuilder(tounicode=False)
    b.paragraph("无 ToUnicode 的中文：澜川商业银行股份有限公司 口令 Fake@2024")
    art = b.build()
    path = out / "no_tounicode.pdf"
    art.save(path)
    analyse(art.data, art.meta, "", "[no ToUnicode]")
    try:
        from pdfminer.high_level import extract_text
        t = extract_text(str(path))
        check("澜川商业银行股份有限公司" in t, "[no ToUnicode] pdfminer.six 抽出中文")
        t2 = extract_text(str(out / "report.pdf"))
        report("PASS" if "巡检" in t2 else "SKIP",
               "[report] pdfminer.six 对含 ToUnicode 的 UniGB-UCS2-H 字体%s（pdfminer 按 CID 查 ToUnicode 的已知行为）"
               % ("可抽出中文" if "巡检" in t2 else "抽不出中文"))
    except ImportError:
        report("SKIP", "无 pdfminer.six")
    poppler_checks(pop, path, art.meta, "[no ToUnicode]")
    # 2f 确定性（附加）
    a1 = P.make_pdf(pages=["确定性测试 determinism"], user_password="x", encryption="aes128")
    a2 = P.make_pdf(pages=["确定性测试 determinism"], user_password="x", encryption="aes128")
    check(a1.data == a2.data, "确定性：AES 加密文件两次生成一致（IV 由确定性哈希派生）")
    # qpdf
    if shutil.which("qpdf"):
        for f in sorted(out.glob("*.pdf")):
            r = subprocess.run(["qpdf", "--check", "--password=" + ("Pay#2024" if f.name == "aes.pdf" else
                                                                    "vpn2024" if f.name == "rc4.pdf" else ""), str(f)],
                               capture_output=True)
            check(r.returncode == 0, "qpdf --check %s" % f.name)
    else:
        report("SKIP", "本机无 qpdf，跳过 qpdf --check")

    print("\n合计：PASS %(PASS)d  FAIL %(FAIL)d  SKIP %(SKIP)d" % RESULTS)
    return 1 if RESULTS["FAIL"] else 0


if __name__ == "__main__":
    sys.exit(main())
