"""textfmt / opsfmt 独立验证：python3 -m fmtkit._selftest.textfmt_check [输出目录]

做法：
1. 用同一种子运行 _selftest.textfmt.run 两次，逐字节比较所有文件与 manifest（确定性）。
2. 对每个样本用与生成代码独立的逻辑解析：按 BOM 解码、检查换行、json.loads、plistlib.loads、configparser、
   ElementTree、独立的 YAML 子集 / HCL 子集 / Java properties / .reg 解析器、shlex、sqlite3 等。
3. 口令密文：openssl passwd -1 交叉验证 MD5-crypt；独立实现的 type 7 解码；独立的 scrypt/PBKDF2 + Cisco base64；
   openssl 解 Navicat / SecureCRT / FortiGate ENC / MobaXterm CFB8；openssl 由私钥推 X25519 公钥；
   独立 RC4 解 Xshell；hashcat 公开示例哈希（Cisco type 8/9、FortiGate AK1）与 RFC 7748 向量校验算法实现本身。
4. 核对每个 planted.value 与测试标记出现在解码后的文本中；核对 Artifact.texts 中每个片段都能在文件
   （原文或解析结果）中找到。
任一检查失败则以非 0 退出。
"""
from __future__ import annotations

import base64
import codecs
import configparser
import hashlib
import io
import json
import os
import plistlib
import random
import re
import shlex
import shutil
import sqlite3
import subprocess
import sys
import uuid
import xml.etree.ElementTree as ET
from pathlib import Path

from ..common import TEST_MARKER, TEST_MARKER_LINE
from ..manifest import ManifestBuilder

SEED = 20240520
DEFAULT_OUT = Path("/tmp/claude-0/-home-user/9d41a253-5120-552e-883a-71dc305eb2e7/scratchpad/textfmt")

RESULTS: list = []
FAIL: list = []


def ok(cond, msg):
    (RESULTS if cond else FAIL).append(("PASS " if cond else "FAIL ") + msg)
    if not cond:
        print("FAIL", msg)
    return cond


def _openssl_exe() -> str:
    """Windows 上 openssl 通常不在 PATH 里，按 keycache 的规则找 PortableGit / Git 自带的那一份。"""
    from ..keycache import find_tool
    return find_tool("openssl") or "openssl"


def openssl(args, data: bytes = b"") -> bytes:
    return subprocess.run([_openssl_exe()] + args, input=data, capture_output=True, check=True).stdout


# ---------------------------------------------------------------------------
# 独立实现的小工具（不 import 被测模块的实现）
# ---------------------------------------------------------------------------

def decode_bom(data: bytes, fallback: str = "utf-8"):
    if data.startswith(codecs.BOM_UTF8):
        return data[3:].decode("utf-8"), "utf-8-sig"
    if data.startswith(codecs.BOM_UTF16_LE):
        return data[2:].decode("utf-16-le"), "utf-16-le"
    if data.startswith(codecs.BOM_UTF16_BE):
        return data[2:].decode("utf-16-be"), "utf-16-be"
    return data.decode(fallback), fallback


def newline_kind(text: str) -> str:
    crlf = text.count("\r\n")
    lf = text.count("\n") - crlf
    cr = text.count("\r") - crlf
    if crlf and not lf and not cr:
        return "CRLF"
    if lf and not crlf and not cr:
        return "LF"
    return "MIXED(crlf=%d lf=%d cr=%d)" % (crlf, lf, cr)


def rc4(key: bytes, data: bytes) -> bytes:
    s = list(range(256))
    j = 0
    for i in range(256):
        j = (j + s[i] + key[i % len(key)]) % 256
        s[i], s[j] = s[j], s[i]
    i = j = 0
    out = bytearray()
    for ch in data:
        i = (i + 1) % 256
        j = (j + s[i]) % 256
        s[i], s[j] = s[j], s[i]
        out.append(ch ^ s[(s[i] + s[j]) % 256])
    return bytes(out)


CISCO7_KEY = b"dsfd;kfoA,.iyewrkldJKDHSUBsgvca69834ncxv9873254k;fg87"


def type7_decode(s: str) -> str:
    seed = int(s[:2], 10)
    raw = bytes.fromhex(s[2:])
    return bytes(b ^ CISCO7_KEY[(seed + i) % len(CISCO7_KEY)] for i, b in enumerate(raw)).decode()


def cisco_b64(raw: bytes) -> str:
    alpha = "./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
    bits = "".join("{:08b}".format(b) for b in raw)
    bits += "0" * (-len(bits) % 6)
    return "".join(alpha[int(bits[i:i + 6], 2)] for i in range(0, len(bits), 6))


def x25519_pub_openssl(priv_b64: str) -> str:
    der = bytes.fromhex("302e020100300506032b656e04220420") + base64.b64decode(priv_b64)
    out = openssl(["pkey", "-inform", "DER", "-pubout", "-outform", "DER"], der)
    return base64.b64encode(out[-32:]).decode()


# --- YAML 子集解析器（仅覆盖块风格映射/序列、双引号与裸标量、{} []） ---

def _yaml_scalar(s: str):
    s = s.strip()
    if s.startswith('"'):
        return json.loads(s)
    if s == "{}":
        return {}
    if s == "[]":
        return []
    if s in ("null", "~"):
        return None
    if s in ("true", "false"):
        return s == "true"
    if re.fullmatch(r"[-+]?\d+", s):
        return int(s)
    if re.fullmatch(r"[-+]?(\d+\.\d*|\.\d+|\d+)([eE][-+]?\d+)?", s):
        return float(s)
    if s in (".inf", "-.inf", ".nan"):
        return float(s.replace(".", ""))
    if s.startswith(("'", "&", "*", "!", "|", ">", "[", "{", "%", "@", "`")):
        raise ValueError("unsupported yaml scalar %r" % s)
    return s


def yaml_parse(text: str):
    lines = []
    for raw in text.split("\n"):
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        if "\t" in raw[:len(raw) - len(raw.lstrip())]:
            raise ValueError("tab indent")
        lines.append((len(raw) - len(raw.lstrip(" ")), raw.strip()))
    pos = [0]

    def split_key(s):
        if s.startswith('"'):
            dec = json.JSONDecoder()
            key, end = dec.raw_decode(s)
            rest = s[end:]
            assert rest.startswith(":"), s
            return key, rest[1:]
        m = re.match(r"^([^:]+?):( |$)(.*)$", s)
        if not m:
            return None
        return m.group(1), m.group(3)

    def block(indent):
        ind, s = lines[pos[0]]
        if s == "-" or s.startswith("- "):
            out = []
            while pos[0] < len(lines) and lines[pos[0]][0] == indent and (lines[pos[0]][1] == "-" or
                                                                        lines[pos[0]][1].startswith("- ")):
                s = lines[pos[0]][1]
                if s == "-":
                    pos[0] += 1
                    out.append(block(lines[pos[0]][0]))
                    continue
                item = s[2:]
                kv = split_key(item) if not item.startswith('"') or re.match(r'^"(?:[^"\\]|\\.)*":', item) else None
                if kv is not None:
                    lines[pos[0]] = (indent + 2, item)
                    out.append(block(indent + 2))
                else:
                    out.append(_yaml_scalar(item))
                    pos[0] += 1
            return out
        out = {}
        while pos[0] < len(lines) and lines[pos[0]][0] == indent:
            s = lines[pos[0]][1]
            if s.startswith("- "):
                break
            k, rest = split_key(s)
            pos[0] += 1
            if rest.strip() == "":
                out[k] = block(lines[pos[0]][0])
            else:
                out[k] = _yaml_scalar(rest)
        return out
    res = block(lines[0][0])
    if pos[0] != len(lines):
        raise ValueError("yaml 未完全解析，停在 %r" % (lines[pos[0]],))
    return res


# --- Java properties 解析器 ---

def props_parse(text: str) -> dict:
    out = {}
    raw = text.split("\n")
    i = 0
    while i < len(raw):
        line = raw[i].lstrip(" \t\f")
        i += 1
        if not line or line[0] in "#!":
            continue
        while (len(line) - len(line.rstrip("\\"))) % 2 == 1:
            line = line[:-1] + (raw[i].lstrip(" \t\f") if i < len(raw) else "")
            i += 1
        k, j, esc = [], 0, False
        while j < len(line):
            c = line[j]
            if esc:
                k.append("\\" + c)
                esc = False
            elif c == "\\":
                esc = True
            elif c in "=: \t\f":
                break
            else:
                k.append(c)
            j += 1
        while j < len(line) and line[j] in " \t\f":
            j += 1
        if j < len(line) and line[j] in "=:":
            j += 1
        while j < len(line) and line[j] in " \t\f":
            j += 1
        out[props_unescape("".join(k))] = props_unescape(line[j:])
    return out


def props_unescape(s: str) -> str:
    out, i = [], 0
    while i < len(s):
        c = s[i]
        if c == "\\" and i + 1 < len(s):
            n = s[i + 1]
            if n == "u":
                out.append(chr(int(s[i + 2:i + 6], 16)))
                i += 6
                continue
            out.append({"t": "\t", "n": "\n", "r": "\r", "f": "\f"}.get(n, n))
            i += 2
            continue
        out.append(c)
        i += 1
    return "".join(out).encode("utf-16", "surrogatepass").decode("utf-16")


# --- .reg 解析器 ---

def reg_parse(text: str):
    lines = text.split("\r\n")
    assert lines[0] == "Windows Registry Editor Version 5.00", lines[0]
    joined = []
    buf = ""
    for ln in lines[1:]:
        if buf:
            ln = ln.lstrip(" ")
        if ln.endswith("\\") and ("=hex" in buf + ln):
            buf += ln[:-1]
            continue
        joined.append(buf + ln)
        buf = ""
    keys = {}
    cur = None
    for ln in joined:
        if not ln:
            continue
        if ln.startswith("["):
            assert ln.endswith("]")
            name = ln[1:-1]
            cur = {} if not name.startswith("-") else None
            keys[name] = cur
            continue
        if ln.startswith("@="):
            name, rest = "@", ln[2:]
        else:
            assert ln.startswith('"'), ln
            j, nm = 1, []
            while ln[j] != '"':
                if ln[j] == "\\":
                    j += 1
                nm.append(ln[j])
                j += 1
            name, rest = "".join(nm), ln[j + 1:]
            assert rest.startswith("="), ln
            rest = rest[1:]
        if rest.startswith('"'):
            assert rest.endswith('"')
            v = re.sub(r"\\(.)", r"\1", rest[1:-1])
            cur[name] = ("REG_SZ", v)
        elif rest.startswith("dword:"):
            assert re.fullmatch(r"dword:[0-9a-f]{8}", rest), rest
            cur[name] = ("REG_DWORD", int(rest[6:], 16))
        elif rest == "-":
            cur[name] = ("DELETE", None)
        else:
            m = re.fullmatch(r"hex(?:\(([0-9a-f]+)\))?:((?:[0-9a-f]{2},)*[0-9a-f]{2})?", rest)
            assert m, rest
            t = int(m.group(1) or "3", 16)
            b = bytes.fromhex((m.group(2) or "").replace(",", ""))
            if t in (1, 2):
                assert b.endswith(b"\x00\x00")
                cur[name] = ({1: "REG_SZ", 2: "REG_EXPAND_SZ"}[t], b[:-2].decode("utf-16-le"))
            elif t == 7:
                assert b.endswith(b"\x00\x00\x00\x00")
                cur[name] = ("REG_MULTI_SZ", b[:-4].decode("utf-16-le").split("\x00"))
            elif t == 11:
                cur[name] = ("REG_QWORD", int.from_bytes(b, "little"))
            else:
                cur[name] = ("REG_BINARY" if t == 3 else "hex(%d)" % t, b)
    for ln in lines[1:]:
        assert len(ln) <= 80, "reg line too long: %d" % len(ln)
    return keys


# --- HCL 子集解析器 ---

_HCL_TOK = re.compile(r'''[ \t]*(?:(?P<nl>\n)|(?P<comment>\#[^\n]*)|(?P<str>"(?:[^"\\\n]|\\.)*")|(?P<num>-?\d+(?:\.\d+)?)|
                       (?P<ident>[A-Za-z_][A-Za-z0-9_\-]*(?:\.[A-Za-z_][A-Za-z0-9_\-]*)*)|(?P<op>[\[\]{},=]))''',
                      re.X)


def hcl_tokens(text):
    toks, pos = [], 0
    text = text.replace("\r\n", "\n")
    while pos < len(text):
        m = _HCL_TOK.match(text, pos)
        if not m or m.end() == pos:
            if text[pos:].strip() == "":
                break
            raise ValueError("HCL 词法错误 @%d: %r" % (pos, text[pos:pos + 30]))
        pos = m.end()
        kind = m.lastgroup
        if kind == "comment":
            continue
        toks.append((kind, m.group(kind)))
    return toks


def hcl_unquote(s):
    body = s[1:-1]
    assert not re.search(r"(?<!\$)\$\{", body.replace("$${", "")), "未转义的插值 %s" % s
    out, i = [], 0
    while i < len(body):
        if body[i] == "\\":
            out.append({"n": "\n", "t": "\t", "r": "\r", '"': '"', "\\": "\\"}[body[i + 1]])
            i += 2
        elif body.startswith("$${", i):
            out.append("${")
            i += 3
        elif body.startswith("%%{", i):
            out.append("%{")
            i += 3
        else:
            out.append(body[i])
            i += 1
    return "".join(out)


def hcl_parse(text):
    toks = hcl_tokens(text)
    p = [0]

    def peek():
        return toks[p[0]] if p[0] < len(toks) else (None, None)

    def take(kind=None, val=None):
        t = toks[p[0]]
        if kind and t[0] != kind or val and t[1] != val:
            raise ValueError("期望 %s %s 得到 %r" % (kind, val, t))
        p[0] += 1
        return t

    def skip_nl():
        while peek()[0] == "nl":
            p[0] += 1

    def expr():
        skip_nl()
        k, v = take()
        if k == "str":
            return hcl_unquote(v)
        if k == "num":
            return float(v) if "." in v else int(v)
        if k == "ident":
            return {"true": True, "false": False, "null": None}.get(v, ("expr", v))
        if v == "[":
            out = []
            while True:
                skip_nl()
                if peek()[1] == "]":
                    take()
                    return out
                out.append(expr())
                skip_nl()
                if peek()[1] == ",":
                    take()
        if v == "{":
            out = {}
            while True:
                skip_nl()
                if peek()[1] == "}":
                    take()
                    return out
                kk, kv = take()
                key = hcl_unquote(kv) if kk == "str" else kv
                take("op", "=")
                out[key] = expr()
                if peek()[1] == ",":
                    take()
        raise ValueError("意外的记号 %r" % ((k, v),))

    def body(end):
        attrs, blocks = {}, []
        while True:
            skip_nl()
            k, v = peek()
            if k is None or (k == "op" and v == "}"):
                if end:
                    take("op", "}")
                return {"attrs": attrs, "blocks": blocks}
            name = take("ident")[1]
            if peek() == ("op", "="):
                take()
                attrs[name] = expr()
                assert peek()[0] in ("nl", None) or peek()[1] == "}", "属性后应换行"
            else:
                labels = []
                while peek()[0] == "str":
                    labels.append(hcl_unquote(take()[1]))
                take("op", "{")
                b = body(True)
                b.update(type=name, labels=labels)
                blocks.append(b)
    return body(False)


# ---------------------------------------------------------------------------
# 采集 Artifact
# ---------------------------------------------------------------------------

class CaptureMB(ManifestBuilder):
    def __init__(self, *a, **k):
        super().__init__(*a, **k)
        self.arts = {}

    def add(self, rel_path, content, **kw):
        self.arts[rel_path] = content
        return super().add(rel_path, content, **kw)


def generate(root: Path) -> CaptureMB:
    from . import textfmt as st
    if root.exists():
        shutil.rmtree(root)
    mb = CaptureMB(root, industry="finance-bank")
    st.run(mb, random.Random(SEED))
    mb.write()
    return mb


# ---------------------------------------------------------------------------
# 逐格式校验
# ---------------------------------------------------------------------------

EXPECT_ENC = {  # 文件名 → (编码, 换行)
    "enc_utf8.txt": ("utf-8", "LF"), "enc_utf8_bom.txt": ("utf-8-sig", "LF"), "enc_gbk.txt": ("gbk", "CRLF"),
    "enc_gb18030.txt": ("gb18030", "CRLF"), "enc_utf16le.txt": ("utf-16-le", "CRLF"),
    "enc_utf16be.txt": ("utf-16-be", "LF"), "staff_accounts.csv": ("utf-8-sig", "CRLF"), "report.ini": ("gbk", "CRLF"),
    "application.properties": ("latin-1", "LF"), "jump.rdp": ("utf-16-le", "CRLF"),
    "autologon.reg": ("utf-16-le", "CRLF"), "app01.xsh": ("utf-16-le", "CRLF"),
    "legacy_xshell5.xsh": ("utf-16-le", "CRLF"), "db01.securecrt.ini": ("utf-8-sig", "CRLF"),
    "corp.mxtsessions": ("utf-8", "CRLF"), "MobaXterm.ini": ("utf-8", "CRLF"), "connections.ncx": ("utf-8", "CRLF"),
}


def decoded(name: str, data: bytes):
    enc, nl = EXPECT_ENC.get(name, ("utf-8", "LF"))
    if enc.startswith("utf-16") or enc == "utf-8-sig":
        txt, got = decode_bom(data)
        ok(got == enc, "%s: BOM/编码 = %s（期望 %s）" % (name, got, enc))
    else:
        ok(not data.startswith((codecs.BOM_UTF8, codecs.BOM_UTF16_LE, codecs.BOM_UTF16_BE)), "%s: 无 BOM" % name)
        txt = data.decode(enc)
    ok(newline_kind(txt) == nl, "%s: 换行 %s（期望 %s）" % (name, newline_kind(txt), nl))
    return txt


def check_all(root: Path, mb: CaptureMB):
    man = json.loads((root / "manifest.json").read_text("utf-8"))
    d = root / "textfmt"
    parsed_strings: dict = {}
    for e in man["files"]:
        name = e["path"].split("/", 1)[1]
        data = (root / e["path"]).read_bytes()
        art = mb.arts[e["path"]]
        if name.endswith(".plist"):
            obj = plistlib.loads(data)
            strings = set(_walk_strings(obj))
            text = "\n".join(strings)
            ok(TEST_MARKER_LINE in strings, "%s: plist 中有测试标记" % name)
            if "binary" in name:
                ok(data.startswith(b"bplist00"), "%s: bplist00 头" % name)
            else:
                ok(data.startswith(b'<?xml version="1.0" encoding="UTF-8"?>') and b"<!DOCTYPE plist" in data,
                   "%s: XML plist 头与 DOCTYPE" % name)
            ok(obj["PayloadContent"][0]["Password"] == "Plist#Wifi2024" and obj["Data"] == b"\x00\x01fake"
               and obj["PayloadVersion"] == 1, "%s: plistlib.loads 往返值一致" % name)
        else:
            text = decoded(name, data)
            ok(TEST_MARKER in text, "%s: 含测试标记" % name)
            strings = set()
        hay_planted = text
        if name.endswith(".reg"):
            # regedit 导出的字符串值里 \\ 与 \" 是转义：埋设值按注册表里的原值写（如 UNC 的单写反斜杠）
            hay_planted = text + "\n" + re.sub(r'\\([\\"])', r"\1", text)
        for pl in e["planted"]:
            ok(pl["value"] in hay_planted, "%s: planted %s 出现在文本中" % (name, pl["value"][:40]))
        parsed_strings[name] = strings
        fn = CHECKS.get(name) or CHECKS.get(Path(name).suffix)
        if name.endswith("_connect_config.json"):
            fn = check_finalshell
        if fn:
            extra = fn(name, text, data, art)
            if extra:
                strings |= set(extra)
        else:
            ok(False, "%s: 没有对应的独立校验" % name)
        # texts 审计
        hay = text + "\n" + "\n".join(strings)
        missing = [t for t in art.texts if not _present(t, hay)]
        ok(not missing, "%s: Artifact.texts 全部可在文件/解析结果中找到%s" % (name, "" if not missing else " 缺 %r" % missing[:5]))


def _present(t, hay):
    from xml.sax.saxutils import escape, quoteattr
    cands = {t, escape(t), quoteattr(t)[1:-1], json.dumps(t, ensure_ascii=False)[1:-1], t.replace('"', '""')}
    return any(c in hay for c in cands)


def _walk_strings(o):
    if isinstance(o, dict):
        for k, v in o.items():
            yield str(k)
            yield from _walk_strings(v)
    elif isinstance(o, list):
        for v in o:
            yield from _walk_strings(v)
    elif isinstance(o, str):
        yield o
    elif isinstance(o, (int, float)) and not isinstance(o, bool):
        yield str(o)
        yield json.dumps(o)


# ---- 普通文本格式 ----

def check_txt(name, text, data, art):
    ok("Zx!Test-2024#01" in text and "13800138000" in text and "张三" in text, "%s: 解码后正文正确" % name)
    if name == "enc_gbk.txt":
        try:
            data.decode("utf-8")
            ok(False, "enc_gbk.txt 不应是合法 UTF-8")
        except UnicodeDecodeError:
            ok(True, "enc_gbk.txt: 不是 UTF-8（确为 GBK 字节）")
    if name == "enc_gb18030.txt":
        ok("𠮷" in text, "enc_gb18030.txt: 含 GBK 外字符 𠮷 且解码正确")
        try:
            text.encode("gbk")
            ok(False, "gb18030 样本应含 GBK 无法编码的字符")
        except UnicodeEncodeError:
            ok(True, "enc_gb18030.txt: 正文无法用 GBK 编码（确需 GB18030）")


def check_csv(name, text, data, art):
    rows = list(__import__("csv").reader(io.StringIO(text, newline="")))
    ok(rows[0] == ["# " + TEST_MARKER_LINE], "csv: 首行为标记注释")
    ok(rows[1][0] == "工号" and len(rows) == 5 and all(len(r) == 7 for r in rows[1:]), "csv: 表头与 3 行 7 列")
    ok(rows[3][1] == "李四, 王五组" and rows[3][6] == 'P"wd,2024', "csv: 含逗号 / 引号单元格往返正确")
    return [c for r in rows for c in r]


def check_tsv(name, text, data, art):
    rows = list(__import__("csv").reader(io.StringIO(text), delimiter="\t"))
    ok(rows[1] == ["ip", "host", "user", "password"] and rows[3][3] == "Ora#Tsv2024", "tsv: 解析正确")


def check_json_generic(name, text, data, art):
    obj = json.loads(text)
    ok(obj["_comment"] == TEST_MARKER_LINE and obj["datasource"]["password"] == "Settle#Json2024",
       "%s: json.loads 往返正确，标记在 _comment" % name)
    return list(_walk_strings(obj))


def check_jsonl(name, text, data, art):
    recs = [json.loads(l) for l in text.strip().split("\n")]
    ok(recs[0] == {"_comment": TEST_MARKER_LINE} and len(recs) == 4 and recs[3]["user"] == "admin",
       "jsonl: 逐行 json.loads 正确")


def check_yaml_k8s(name, text, data, art):
    obj = yaml_parse(text)
    exp = {"apiVersion": "v1", "kind": "Secret", "metadata": {"name": "db-credentials", "namespace": "settle"},
           "type": "Opaque", "stringData": {"DB_HOST": "10.20.2.30", "DB_USER": "settle",
                                            "DB_PASSWORD": "Yaml#Secret2024: x", "REDIS_PASSWORD": "yes"},
           "ports": [3306, 6379], "enabled": True, "note": "由 张三 维护"}
    ok(obj == exp, "k8s_secret.yaml: 独立 YAML 解析结果与原数据一致（含需引号的 'yes'、': '）")
    return list(_walk_strings(obj))


def check_xml(name, text, data, art):
    root = ET.fromstring(data)
    cs = root.find("connectionStrings/add").get("connectionString")
    ok(cs == "Server=10.20.2.31;Database=Settle;User Id=sa;Password=Xml&Sa<2024>;", "xml: 属性转义往返正确")
    ok(root.find("appSettings/add").get("value") == "Smtp#Xml2024", "xml: appSettings 值正确")
    desc = "".join(root.find("description").itertext())
    ok(desc == "备注：勿外传 内部系统", "xml: 混排内容正确")
    ok(TEST_MARKER_LINE in text.split("\n")[1], "xml: 声明后为标记注释")
    return [cs, desc] + [a for el in root.iter() for a in el.attrib.values()]


def check_ini(name, text, data, art):
    cp = configparser.ConfigParser(interpolation=None)
    cp.read_string(text)
    ok(cp["database"]["password"] == "Ini#Rpt2024" and cp["ftp"]["server"] == "ftp.corp.example.com",
       "report.ini: configparser（GBK 解码）读取正确")


def check_redis(name, text, data, art):
    kv = [l.split(" ", 1) for l in text.strip().split("\n") if not l.startswith("#")]
    ok(["requirepass", "Redis#Conf2024"] in kv and sum(1 for k in kv if k[0] == "rename-command") == 2,
       "redis.conf: 键值与重复键正确")


def check_props(name, text, data, art):
    ok(all(ord(c) < 128 for c in text), "properties: 纯 ASCII（非 ASCII 已 \\u 转义）")
    p = props_parse(text)
    exp = {"spring.datasource.url": "jdbc:postgresql://10.20.2.33:5432/crm", "spring.datasource.username": "crm",
           "spring.datasource.password": "PropCrm-2024", "spring.datasource.hint": "a=b:c#d!e",
           "app.owner": "张三", "key with space": " leading space"}
    ok(p == exp, "properties: 独立 Java 规则解析与原数据一致")
    ok(props_unescape(text.split("\n")[0][1:]) == TEST_MARKER_LINE, "properties: 标记注释可还原")
    return list(p.keys()) + list(p.values())


def check_env(name, text, data, art):
    names = ["DB_HOST", "DB_PASSWORD", "JWT_SECRET", "SMTP_URL"]
    f = OUT_ROOT / "run_a" / "textfmt" / name
    from ..keycache import find_tool, msys_path
    bash = find_tool("bash")          # Windows 上 bash 不在 PATH 时用 PortableGit / Git 自带的那一份
    if not bash:
        print("SKIP app.env: 本机没有 bash，跳过 source 复测")
        return []
    out = subprocess.run([bash, "-c", 'set -a; . "$1"; printf "%s\\0" ' + " ".join('"$%s"' % n for n in names),
                          "x", msys_path(f)], capture_output=True, check=True).stdout.decode().split("\0")[:-1]
    env = dict(zip(names, out))
    ok(env == {"DB_HOST": "10.20.2.34", "DB_PASSWORD": "Env Pass$2024", "JWT_SECRET": "lcbnk-fake-jwt-secret-0001",
               "SMTP_URL": "smtp://mail.example.com:587"}, "app.env: bash source 后变量值与原数据一致（含 $ 与空格）")
    return list(env.values())


def check_log(name, text, data, art):
    ls = text.strip().split("\n")
    pat = re.compile(r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d,\d{3} (INFO |WARN |ERROR) \[\w+\] .+$")
    ok(ls[0] == "# " + TEST_MARKER_LINE and all(pat.match(l) for l in ls[1:]), "app.log: 行格式正确")
    ok(ls[2].startswith("2024-05-20 09:30:01,123"), "app.log: 时间戳来自调用方（含毫秒）")


def check_md(name, text, data, art):
    ls = text.split("\n")
    ok(ls[0] == "# 运维交接" and ls[2] == "> " + TEST_MARKER_LINE, "md: 标题与标记引用行")
    tbl = [l for l in ls if l.startswith("|")]
    ok(len(tbl) == 4 and all(len(re.split(r"(?<!\\)\|", l)) == 6 for l in tbl), "md: GFM 表格 4 行 4 列（| 已转义）")
    ok("```bash" in ls and ls.count("```") == 1, "md: 代码围栏正确")


def _mysql_literals(s):
    out, i = [], 0
    while i < len(s):
        c = s[i]
        if c == "'":
            j, buf = i + 1, []
            while True:
                if s[j] == "\\":
                    buf.append({"n": "\n", "0": "\0", "t": "\t"}.get(s[j + 1], s[j + 1]))
                    j += 2
                elif s[j] == "'" and j + 1 < len(s) and s[j + 1] == "'":
                    buf.append("'")
                    j += 2
                elif s[j] == "'":
                    break
                else:
                    buf.append(s[j])
                    j += 1
            out.append("".join(buf))
            i = j + 1
        elif c.isdigit():
            m = re.match(r"\d+", s[i:])
            out.append(int(m.group()))
            i += m.end()
        else:
            i += 1
    return out


def check_sql(name, text, data, art):
    ins = [l for l in text.split("\n") if l.startswith("INSERT INTO `sys_user`")]
    vals = [_mysql_literals(l.split(" VALUES ", 1)[1]) for l in ins]
    ok(vals[1] == [2, "o'brien", "Back\\slash'2024", "13900139000", "2024-05-20 09:30:00"],
       "init.sql: 按 MySQL 字面量规则（'' 与 \\\\）解析值正确")
    ok("CREATE TABLE `sys_user`" in text and "PRIMARY KEY (`id`)" in text, "init.sql: 建表语句")
    # 用 sqlite 方言再生成一份并真实执行
    from .. import textfmt as T
    import datetime as dt
    a = T.write_sql(dialect="sqlite", tables=[{"name": "t", "columns": [{"name": "id", "type": "INTEGER", "pk": True},
                                                                       ("s", "TEXT"), ("b", "BLOB"), ("f", "REAL")],
                                               "rows": [[1, "o'brien \\ 中文", b"\x00\xff", 1.5],
                                                        [2, None, b"", -0.25]]}])
    con = sqlite3.connect(":memory:")
    con.executescript(a.data.decode())
    rows = con.execute("select id, s, b, f from t order by id").fetchall()
    ok(rows == [(1, "o'brien \\ 中文", b"\x00\xff", 1.5), (2, None, b"", -0.25)], "write_sql(sqlite): sqlite3 执行并读回一致")
    return [x for v in vals for x in v if isinstance(x, str)]


# ---- 运维格式 ----

def check_rdp(name, text, data, art):
    settings = {}
    for l in text.split("\r\n")[:-1]:
        n, t, v = l.split(":", 2)
        assert t in ("i", "s", "b"), l
        settings[n] = (t, v)
    ok(settings["full address"] == ("s", "10.20.1.50:3389") and settings["username"] == ("s", "CORP\\administrator"),
       "rdp: 设置行 name:type:value 解析正确")
    blob = bytes.fromhex(settings["password 51"][1])
    ok(settings["password 51"][1].upper().startswith("01000000D08C9DDF0115D1118C7A00C04FC297EB"), "rdp: DPAPI 头")
    # 结构解析
    o = 0

    def u32():
        nonlocal o
        v = int.from_bytes(blob[o:o + 4], "little")
        o += 4
        return v
    ver = u32()
    prov = blob[o:o + 16]
    o += 16
    mkv = u32()
    o += 16
    flags = u32()
    dl = u32()
    desc = blob[o:o + dl].decode("utf-16-le")
    o += dl
    alg, alen, sl = u32(), u32(), u32()
    o += sl
    hk, ah, ahl, h2 = u32(), u32(), u32(), u32()
    o += hk + h2
    dlen = u32()
    o += dlen
    slen = u32()
    o += slen
    ok(ver == 1 and prov == bytes.fromhex("d08c9ddf0115d1118c7a00c04fc297eb") and mkv == 1 and flags == 0
       and desc == "psw\x00" and alg == 0x6610 and alen == 256 and sl == 32 and ah == 0x800E and ahl == 512
       and dlen % 16 == 0 and slen == 64 and o == len(blob),
       "rdp: DPAPI blob 字段逐个解析、长度自洽（AES-256/SHA-512, 数据 %d 字节）" % dlen)
    return [v for _, v in settings.values()]


def check_ovpn(name, text, data, art):
    for tag in ("ca", "cert", "tls-auth", "auth-user-pass"):
        ok(text.count("<%s>" % tag) == 1 and text.count("</%s>" % tag) == 1, "ovpn: <%s> 块成对" % tag)
    up = re.search(r"<auth-user-pass>\n(.*)\n(.*)\n</auth-user-pass>", text)
    ok(up and up.groups() == ("zhangsan", "Ovpn#User2024"), "ovpn: 内联 auth-user-pass 两行")
    key = re.search(r"-----BEGIN OpenVPN Static key V1-----\n(.*?)\n-----END", text, re.S).group(1).split("\n")
    ok(len(key) == 16 and all(re.fullmatch(r"[0-9a-f]{32}", k) for k in key), "ovpn: 静态密钥 16×32 hex")
    ok("remote vpn.corp.example.com 1194" in text and "key-direction 1" in text, "ovpn: remote / key-direction")


def check_wg(name, text, data, art):
    cp = configparser.ConfigParser(strict=False, interpolation=None)
    cp.optionxform = str
    cp.read_string(text)
    priv = cp["Interface"]["PrivateKey"]
    pub_openssl = x25519_pub_openssl(priv)
    ok(pub_openssl == art.meta["keys"]["interface"]["public_key"], "wg0.conf: openssl 由私钥推出的公钥 = meta 公钥")
    peer = art.meta["keys"]["peer0"]
    ok(x25519_pub_openssl(peer["private_key"]) == cp["Peer"]["PublicKey"], "wg0.conf: Peer 公钥与其私钥匹配（openssl）")
    ok(len(base64.b64decode(cp["Peer"]["PresharedKey"])) == 32 and cp["Peer"]["AllowedIPs"] == "10.8.0.0/24, 10.20.0.0/16",
       "wg0.conf: PSK 32 字节、AllowedIPs")
    k = base64.b64decode(priv)
    ok(k[0] & 7 == 0 and k[31] & 0x80 == 0 and k[31] & 0x40, "wg0.conf: 私钥已 clamp")


def check_ssh(name, text, data, art):
    hosts = re.findall(r"^Host (.+)$", text, re.M)
    ok(hosts == ["bastion", "db-*"], "ssh_config: Host 块")
    ok("    HostName 203.0.113.20" in text and "    StrictHostKeyChecking no" in text and
       "    LocalForward 13306 10.20.2.30:3306" in text and text.split("\n")[1] == "ServerAliveInterval 60",
       "ssh_config: 选项名映射与 yes/no")


def check_tns(name, text, data, art):
    body = "\n".join(l for l in text.split("\n") if not l.startswith("#"))
    depth, mn = 0, 0
    for c in body:
        depth += (c == "(") - (c == ")")
        mn = min(mn, depth)
    ok(depth == 0 and mn == 0, "tnsnames.ora: 括号配对")
    ok(re.findall(r"^(\w+) =$", text, re.M) == ["SETTLE", "CRMRAC", "LEGACY"], "tnsnames.ora: 三个别名")
    ok("(HOST = 10.20.2.42)(PORT = 1521)" in text and "(SID = ORCL)" in text and "(LOAD_BALANCE = yes)" in text,
       "tnsnames.ora: RAC 地址列表 / SID")


def check_odbc(name, text, data, art):
    cp = configparser.ConfigParser(interpolation=None)
    cp.optionxform = str
    cp.read_string(text)
    ok(cp["ODBC Data Sources"]["SettleMySQL"] == "结算库" and cp["CrmPG"]["PWD"] == "Odbc#Pg2024"
       and cp["CrmPG"]["SSLMode"] == "require", "odbc.ini: configparser 读取 DSN 正确")


def check_cisco(name, text, data, art):
    m5 = re.search(r"^enable secret 5 (\$1\$([./0-9A-Za-z]{4})\$[./0-9A-Za-z]{22})$", text, re.M)
    ref = openssl(["passwd", "-1", "-salt", m5.group(2), "Cisco#Enable2024"]).decode().strip()
    ok(ref == m5.group(1), "cisco: enable secret 5 与 openssl passwd -1 结果一致 (%s)" % ref)
    m5b = re.search(r"^username noc privilege 15 secret 5 (\$1\$(\w{4})\$\S{22})$", text, re.M)
    ok(openssl(["passwd", "-1", "-salt", m5b.group(2), "Cisco#Noc2024"]).decode().strip() == m5b.group(1),
       "cisco: username noc secret 5 与 openssl 一致")
    m9 = re.search(r"^username netadmin privilege 15 secret 9 \$9\$([./0-9A-Za-z]{14})\$([./0-9A-Za-z]{43})$", text, re.M)
    dk = hashlib.scrypt(b"Cisco#Adm2024", salt=m9.group(1).encode(), n=16384, r=1, p=1, dklen=32)
    ok(cisco_b64(dk) == m9.group(2), "cisco: secret 9 独立重算 scrypt 一致")
    for pat, pw in ((r"^username legacy privilege 15 password 7 ([0-9A-F]+)$", "Cisco#Old2024"),
                    (r"^enable password 7 ([0-9A-F]+)$", "Cisco#En7"), (r"^ password 7 ([0-9A-F]+)$", "Cisco#Vty2024"),
                    (r"^ key 7 ([0-9A-F]+)$", "Tac#Key2024")):
        mm = re.search(pat, text, re.M)
        ok(mm and type7_decode(mm.group(1)) == pw, "cisco: type 7 独立解码 = %s" % pw)
    ok(re.search(r"^snmp-server community Lcbnk-RW-2024 RW 10$", text, re.M) and
       " permit tcp 10.20.0.0 0.0.0.255 host 10.20.9.10 eq 22" in text and
       " ip address 10.20.0.1 255.255.255.0" in text and text.rstrip().endswith("end"),
       "cisco: SNMP / ACL 通配符 / 接口地址 / end")
    ok(re.search(r"^banner motd \^C\n" + re.escape(TEST_MARKER_LINE), text, re.M), "cisco: banner 中含标记")


_HW = r"[\x21-\x7e]"


def check_huawei(name, text, data, art):
    ciph = re.findall(r"cipher (%\^%#.+?%\^%#)", text)
    ok(len(ciph) == 3 and all(re.fullmatch(r"%\^%#" + _HW + r"+%\^%#", c) and "?" not in c for c in ciph),
       "huawei: %^%#...%^%# 密文格式（3 处）")
    irr = re.findall(r"irreversible-cipher (\S+)$", text, re.M)
    ok(len(irr) == 1 and re.fullmatch(r"\$1a\$[^$?\s]{12}\$[^$?\s]{44}\$", irr[0]), "huawei: irreversible-cipher $1a$ 格式")
    ok(" rule 5 permit tcp source 10.20.0.0 0.0.0.255 destination 10.20.9.10 0 destination-port eq 22" in text
       and " rule 15 deny ip logging" in text and "acl number 2000" in text, "huawei: ACL 规则语法")
    ok(text.startswith("!Software Version V200R010C00SPC600") and text.rstrip().endswith("return"), "huawei: 头尾")


def check_h3c(name, text, data, art):
    cs = re.findall(r"cipher (\$c\$3\$(\S+))", text)
    ok(cs and all(len(base64.b64decode(c[1], validate=True)) > 16 for c in cs), "%s: $c$3$ base64 格式" % name)
    hs = re.findall(r"hash \$h\$6\$([A-Za-z0-9+/=]{16})\$([A-Za-z0-9+/=]{88})$", text, re.M)
    if "v5" in name:
        ok(not hs and "super password level 3 cipher $c$3$" in text and "acl number 2001" in text and
           "authorization-attribute level 3" in text, "%s: Comware 5 语法" % name)
    else:
        ok(len(hs) == 2 and all(len(base64.b64decode(h[1])) == 64 and len(base64.b64decode(h[0])) == 12 for h in hs),
           "%s: $h$6$ 盐 12 字节 / 摘要 64 字节" % name)
        ok("acl advanced 3001" in text and " rule 0 comment 运维网段 SSH" in text and
           " password simple H3c#Ftp2024" in text and "authorization-attribute user-role network-admin" in text,
           "%s: Comware 7 语法（acl advanced / rule comment / user-role）" % name)


def check_forti(name, text, data, art):
    lines = [l.strip() for l in text.split("\n") if l.strip() and not l.startswith("#")]
    depth = 0
    for l in lines:
        if l.startswith("config "):
            depth += 1
        elif l == "end":
            depth -= 1
    edits = sum(l.startswith("edit ") for l in lines)
    ok(depth == 0 and edits == sum(l == "next" for l in lines), "fortigate: config/end 与 edit/next 配对")
    for user, pw in (("admin", "Forti#Adm2024"), ("auditor", "Forti#Aud2024")):
        m = re.search(r'edit "%s".*?set password ENC SH2(\S+)' % user, text, re.S)
        raw = base64.b64decode(m.group(1))
        magic = bytes.fromhex("a388ba2e424cb04a537930c13107cc3fa1329029a9815b70")
        ok(len(raw) == 44 and hashlib.sha256(raw[:12] + pw.encode() + magic).digest() == raw[12:],
           "fortigate: %s 的 SH2 哈希独立重算一致" % user)
    for pat, pw in ((r"set psksecret ENC (\S+)", "Psk#Branch2024"), (r"set password ENC (?!SH2)(\S+)", "Ldap#Fgt2024")):
        raw = base64.b64decode(re.search(pat, text).group(1))
        pt = openssl(["enc", "-d", "-aes-128-cbc", "-nopad", "-K", b"Mary had a littl".hex(),
                      "-iv", (raw[:4] + b"\0" * 12).hex()], raw[4:])
        ok(pt.rstrip(b"\0").decode() == pw, "fortigate: ENC 字段用 openssl AES-128-CBC 解出 %s" % pw)


def check_reg(name, text, data, art):
    keys = reg_parse(text)
    w = keys[r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon"]
    p = keys[r"HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\corp-db"]
    ok(w["DefaultPassword"] == ("REG_SZ", "Reg#Kiosk2024") and w["Shell"] == ("REG_EXPAND_SZ", r"%SystemRoot%\explorer.exe")
       and w["Notes"] == ("REG_MULTI_SZ", ["自助终端", "联系人 张三"]) and w["LastLogonTime"] == ("REG_QWORD", 133606926000000000)
       and w["Blob"] == ("REG_BINARY", bytes(range(48))) and w["MultiLine"] == ("REG_SZ", "第一行\n第二行")
       and w["@"] == ("REG_SZ", "默认值"), "reg: 独立解析 REG_SZ/EXPAND_SZ/MULTI_SZ/QWORD/BINARY/hex(1)/默认值 往返一致")
    ok(p["PortNumber"] == ("REG_DWORD", 22) and p["PublicKeyFile"] == ("REG_SZ", r"C:\Users\lcbnk\.ssh\corp.ppk")
       and p["TestSampleMarker"] == ("REG_SZ", TEST_MARKER_LINE), "reg: dword / 反斜杠转义 / 标记值")
    ok(keys[r"-HKEY_CURRENT_USER\Software\Obsolete"] is None, "reg: 删除键 [-...]")
    ok(text.endswith("\r\n\r\n") or text.endswith("]\r\n\r\n"), "reg: 结尾空行")
    out = []
    for k in keys.values():
        for t, v in (k or {}).values():
            out += v if isinstance(v, list) else [str(v)]
    return out + list(keys)


def check_plist(name, text, data, art):
    return None  # 已在 check_all 中用 plistlib 校验


def check_ipynb(name, text, data, art):
    nb = json.loads(text)
    ok(nb["nbformat"] == 4 and nb["nbformat_minor"] == 5 and nb["metadata"]["kernelspec"]["name"] == "python3",
       "ipynb: nbformat 4.5 / kernelspec")
    ids = [c["id"] for c in nb["cells"]]
    ok(len(set(ids)) == len(ids) and all(re.fullmatch(r"[a-zA-Z0-9-_]{1,64}", i) for i in ids), "ipynb: cell id 唯一且合法")
    good = True
    for c in nb["cells"]:
        good &= set(c) >= {"cell_type", "id", "metadata", "source"} and isinstance(c["source"], list)
        if c["cell_type"] == "code":
            good &= "execution_count" in c and isinstance(c["outputs"], list)
            for o in c["outputs"]:
                req = {"stream": {"name", "text"}, "execute_result": {"data", "metadata", "execution_count"},
                       "display_data": {"data", "metadata"}, "error": {"ename", "evalue", "traceback"}}[o["output_type"]]
                good &= req <= set(o)
        else:
            good &= "outputs" not in c and "execution_count" not in c
    ok(good, "ipynb: 每个 cell / output 满足 nbformat v4 schema 必填字段")
    src = "".join(nb["cells"][1]["source"])
    ok("password='Nb#Ro2024'" in src and text.startswith('{\n "cells": ['), "ipynb: 源码按行拆分可拼回；Jupyter 风格 indent=1")
    return list(_walk_strings(nb))


def check_har(name, text, data, art):
    import datetime as dt
    h = json.loads(text)["log"]
    ok(h["version"] == "1.2" and h["comment"] == TEST_MARKER_LINE and h["creator"]["name"], "har: log.version 1.2")
    good = True
    for e in h["entries"]:
        dt.datetime.fromisoformat(e["startedDateTime"])
        good &= {"startedDateTime", "time", "request", "response", "cache", "timings"} <= set(e)
        good &= {"method", "url", "httpVersion", "cookies", "headers", "queryString", "headersSize", "bodySize"} <= set(e["request"])
        good &= {"status", "statusText", "httpVersion", "cookies", "headers", "content", "redirectURL", "headersSize",
                 "bodySize"} <= set(e["response"])
        good &= {"size", "mimeType"} <= set(e["response"]["content"]) and {"send", "wait", "receive"} <= set(e["timings"])
        t = e["timings"]
        good &= abs(sum(v for v in t.values() if v >= 0) - e["time"]) < 1e-6
    ok(good, "har: 每个 entry 满足 HAR 1.2 必填字段、timings 之和 = time")
    e0 = h["entries"][0]
    ok(e0["request"]["queryString"] == [{"name": "redirect", "value": "/home"}] and
       json.loads(e0["request"]["postData"]["text"])["password"] == "Har#Login2024" and
       e0["startedDateTime"] == "2024-05-20T09:30:00.000+08:00", "har: queryString 解码 / postData / 时间")
    return list(_walk_strings(h))


def check_postman(name, text, data, art):
    c = json.loads(text)
    ok(c["info"]["schema"] == "https://schema.getpostman.com/json/collection/v2.1.0/collection.json" and
       uuid.UUID(c["info"]["_postman_id"]).version == 4 and TEST_MARKER_LINE in c["info"]["description"],
       "postman: v2.1 schema / _postman_id / 标记在 description")

    def reqs(items):
        for it in items:
            if "item" in it:
                yield from reqs(it["item"])
            else:
                yield it
    rs = list(reqs(c["item"]))
    ok(len(rs) == 3 and all("method" in r["request"] and "raw" in r["request"]["url"] for r in rs),
       "postman: 嵌套文件夹中 3 个请求")
    ok(c["auth"] == {"type": "bearer", "bearer": [{"key": "token", "value": "{{token}}", "type": "string"}]},
       "postman: 集合级 bearer auth 结构")
    basic = {kv["key"]: kv["value"] for kv in rs[2]["request"]["auth"]["basic"]}
    ok(basic == {"username": "legacy", "password": "Pm#Basic2024"} and
       rs[1]["request"]["url"]["query"] == [{"key": "dept", "value": "finance"}, {"key": "page", "value": "1"}] and
       rs[2]["request"]["url"]["host"] == ["10", "20", "4", "5"] and rs[2]["request"]["url"]["port"] == "8080",
       "postman: basic auth / url 拆分（host/port/query）")
    ok({v["key"]: v["value"] for v in c["variable"]}["admin_password"] == "Pm#Admin2024", "postman: 集合变量")
    return list(_walk_strings(c))


def check_openapi(name, text, data, art):
    if name.endswith(".json"):
        doc = json.loads(text)
    else:
        doc = yaml_parse(text)
        other = json.loads((OUT_ROOT / "run_a" / "textfmt" / "openapi.json").read_text("utf-8"))
        ok(doc == other, "openapi.yaml: 独立 YAML 解析结果与 openapi.json 完全相同")
    ok(doc["openapi"] == "3.0.3" and set(doc["paths"]) == {"/auth/token", "/users/{id}"} and
       doc["components"]["securitySchemes"]["bearerAuth"]["scheme"] == "bearer", "%s: OpenAPI 3.0.3 结构" % name)
    ex = doc["paths"]["/auth/token"]["post"]["requestBody"]["content"]["application/json"]
    ok(ex["example"]["app_secret"] == "Oa#Secret2024" and ex["schema"]["properties"]["ttl"] == {"type": "integer"},
       "%s: example 与推断 schema" % name)
    return list(_walk_strings(doc))


def check_tf(name, text, data, art):
    t = hcl_parse(text)
    bl = {(b["type"], tuple(b["labels"])): b for b in t["blocks"]}
    ok(set(bl) == {("terraform", ()), ("provider", ("alicloud",)), ("variable", ("db_password",)),
                   ("resource", ("alicloud_db_instance", "settle")), ("resource", ("alicloud_db_account", "app")),
                   ("output", ("db_endpoint",))}, "main.tf: 独立 HCL 解析出 6 个块")
    db = bl[("resource", ("alicloud_db_instance", "settle"))]["attrs"]
    ok(db["tags"]["note"] == "literal ${not_interpolated}" and db["vswitch_id"] == ("expr", "alicloud_vswitch.db.id")
       and db["instance_storage"] == 100 and db["security_ips"] == ["10.20.0.0/16", "192.168.100.0/24"],
       "main.tf: 字符串 $${ 转义、引用表达式、数字、列表")
    var = bl[("variable", ("db_password",))]["attrs"]
    acct = bl[("resource", ("alicloud_db_account", "app"))]
    ok(var == {"type": ("expr", "string"), "sensitive": True, "default": "Tf#Default2024"} and
       acct["blocks"][0]["type"] == "lifecycle" and
       acct["blocks"][0]["attrs"]["ignore_changes"] == [("expr", "account_password")] and
       bl[("terraform", ())]["attrs"]["required_providers"]["alicloud"]["source"] == "aliyun/alicloud",
       "main.tf: variable / 嵌套 lifecycle 块 / 对象属性")
    out = []
    for b in t["blocks"]:
        out += b["labels"] + list(_walk_strings({k: v for k, v in b["attrs"].items() if not isinstance(v, tuple)}))
    return out


def check_tfvars(name, text, data, art):
    t = hcl_parse(text)
    ok(not t["blocks"] and t["attrs"] == {"db_password": "Tfvars#Prod2024", "allowed_cidrs": ["10.20.0.0/16"],
                                         "instance_count": 3, "tags": {"Owner": "ops", "Cost-Center": "IT-01"}},
       "terraform.tfvars: 独立 HCL 解析往返一致")
    return list(_walk_strings(t["attrs"]))


def check_tfstate(name, text, data, art):
    s = json.loads(text)
    ok(s["version"] == 4 and s["serial"] == 7 and uuid.UUID(s["lineage"]) and s["terraform_version"] == "1.5.7"
       and "check_results" in s, "tfstate: version=4 / serial / lineage UUID")
    good = True
    for r in s["resources"]:
        good &= {"mode", "type", "name", "provider", "instances"} <= set(r) and r["provider"].startswith('provider["')
        for i in r["instances"]:
            good &= {"schema_version", "attributes", "sensitive_attributes", "private"} <= set(i)
            good &= all(p and all(st["type"] == "get_attr" and st["value"] in i["attributes"] for st in p)
                        for p in i["sensitive_attributes"])
            json.loads(base64.b64decode(i["private"]))
    ok(good, "tfstate: resources/instances 字段与 sensitive_attributes 路径合法")
    ok(s["outputs"]["admin_password"] == {"value": "Tfstate#Out2024", "type": "string", "sensitive": True} and
       s["outputs"]["test_sample_marker"]["value"] == TEST_MARKER_LINE and s["resources"][1]["module"] == "module.ci",
       "tfstate: outputs（sensitive）/ 标记输出 / module")
    return list(_walk_strings(s))


def check_xsh(name, text, data, art):
    cp = configparser.ConfigParser(interpolation=None)
    cp.optionxform = str
    cp.read_string(text)
    enc = base64.b64decode(cp["CONNECTION:AUTHENTICATION"]["Password"])
    if "legacy" in name:
        key = hashlib.md5(b"!X@s#h$e%l^l&").digest()
        pt = rc4(key, enc).decode()
        ok(pt == "Xsh5#Adm2024" and cp["SessionInfo"]["Version"] == "5.0", "xsh 5.0: 独立 RC4(MD5 常量) 解出明文")
    else:
        key = hashlib.sha256((art.meta["win_user"] + art.meta["win_sid"]).encode()).digest()
        pt = rc4(key, enc[:-32])
        ok(pt.decode() == "Xsh#Root2024" and hashlib.sha256(pt).digest() == enc[-32:],
           "xsh 6.0: 独立 RC4(SHA256(user+SID)) 解出明文且 SHA256 校验通过")
    ok(cp["CONNECTION"]["Host"] and cp["CONNECTION"]["Port"] == "22" and cp["CONNECTION"]["Protocol"] == "SSH",
       "%s: configparser 读 [CONNECTION]" % name)


def check_securecrt(name, text, data, art):
    kv = {}
    lines = text.split("\r\n")
    i = 0
    while i < len(lines):
        m = re.match(r'^([SDZB]):"([^"]+)"=(.*)$', lines[i])
        if m:
            t, k, v = m.groups()
            if t == "Z":
                n = int(v, 16)
                kv[k] = [l[1:] for l in lines[i + 1:i + 1 + n]]
                i += n
            elif t == "D":
                assert re.fullmatch(r"[0-9a-f]{8}", v), v
                kv[k] = int(v, 16)
            else:
                kv[k] = v
        i += 1
    ok(kv["[SSH2] Port"] == 22 and kv["Hostname"] == "10.20.1.17" and kv["Description"][0] == TEST_MARKER_LINE
       and kv["Description"][2] == "维护窗口 周六 02:00", 'securecrt: S:/D:/Z: 行解析（端口 D 十六进制、Z 多行）')
    ct = bytes.fromhex(kv["Password V2"].split(":", 1)[1])
    pt = openssl(["enc", "-d", "-aes-256-cbc", "-nopad", "-K", hashlib.sha256(b"").hexdigest(), "-iv", "00" * 16], ct)
    n = int.from_bytes(pt[:4], "little")
    ok(kv["Password V2"].startswith("02:") and pt[4:4 + n] == b"Crt#Ora2024" and
       hashlib.sha256(pt[4:4 + n]).digest() == pt[4 + n:4 + n + 32], "securecrt: openssl AES-256-CBC 解出 Password V2 并校验 SHA256")
    return [str(v) for v in kv.values() if not isinstance(v, list)] + kv["Description"]


def _moba_sessions(text):
    cp = configparser.RawConfigParser(strict=False, delimiters=("=",))
    cp.optionxform = str
    cp.read_string(text)
    out = {}
    for sec in cp.sections():
        if not sec.startswith("Bookmarks"):
            continue
        for k, v in cp[sec].items():
            if k in ("SubRep", "ImgNum"):
                continue
            parts = v.split("#")
            f = parts[2].split("%")
            out[k] = {"icon": parts[1], "type": f[0], "host": f[1], "port": f[2], "user": f[3], "font": parts[3][:8]}
    return cp, out


def check_mxt(name, text, data, art):
    cp, s = _moba_sessions(text)
    ok(s["app01 (root)"] == {"icon": "109", "type": "0", "host": "10.20.1.15", "port": "22", "user": "root",
                             "font": "MobaFont"} and s["jump-rdp"]["type"] == "4" and s["jump-rdp"]["port"] == "3389"
       and s["sw-telnet"]["type"] == "1" and cp["Bookmarks_1"]["SubRep"] == "生产环境",
       "mxtsessions: configparser + 按 #/% 拆分会话串（SSH/RDP/Telnet 类型码、主机、端口）")
    return [v for d in s.values() for v in d.values()] + list(s) + ["生产环境"]


def check_mobaini(name, text, data, art):
    cp, s = _moba_sessions(text)
    key = hashlib.sha512(b"Moba#Master2024").digest()[:32]
    iv = openssl(["enc", "-aes-256-ecb", "-nopad", "-K", key.hex()], b"\0" * 16)
    good = True
    for k, exp in (("ssh22:root@10.20.1.15", "Moba#Root2024"), ("rdp3389:administrator@10.20.1.50", "Moba#Rdp2024")):
        ct = base64.b64decode(cp["Passwords"][k])
        pt = openssl(["enc", "-d", "-aes-256-cfb8", "-K", key.hex(), "-iv", iv.hex()], ct)
        good &= pt.decode() == exp
    ok(good and len(s) == 3, "MobaXterm.ini: openssl AES-256-CFB8（IV=AES-ECB(key,0)）解出 [Passwords] 两条明文")
    return [v for d in s.values() for v in d.values()] + list(s)


def check_finalshell(name, text, data, art):
    o = json.loads(text)
    raw = base64.b64decode(o["password"])
    ok(o["host"] == "10.20.1.15" and o["user_name"] == "root" and o["port"] == 22 and len(raw) >= 16
       and (len(raw) - 8) % 8 == 0 and name == o["id"] + "_connect_config.json" and o["create_time"] == 1716168600000
       and TEST_MARKER_LINE in o["description"], "finalshell: JSON 字段 / 口令 base64 长度 8+8n / 文件名 / 毫秒时间戳")
    return list(_walk_strings(o))


def check_ncx(name, text, data, art):
    root = ET.fromstring(data)
    ok(root.tag == "Connections" and root.get("Ver") == "1.1" and len(root) == 3, "ncx: <Connections Ver=\"1.1\"> 三个连接")
    good = True
    exp = {"结算库-生产": ("Ncx#Root2024", "Ncx#Ssh2024", "MYSQL", "3306"), "CRM-PG": ("Ncx#Pg2024", None, "POSTGRESQL", "5432"),
           "ERP-ORA": ("Ncx#Ora2024", None, "ORACLE", "1521")}
    for c in root:
        pw, sshpw, typ, port = exp[c.get("ConnectionName")]
        for attr, want in (("Password", pw), ("SSH_Password", sshpw)):
            if want is None:
                good &= c.get(attr) == ""
                continue
            ct = bytes.fromhex(c.get(attr))
            pt = openssl(["enc", "-d", "-aes-128-cbc", "-K", b"libcckeylibcckey".hex(), "-iv", b"libcciv libcciv ".hex()], ct)
            good &= pt.decode() == want and c.get(attr) == c.get(attr).upper()
        good &= c.get("ConnType") == typ and c.get("Port") == port
    ok(good, "ncx: openssl AES-128-CBC（Navicat 公开 key/iv）解出全部 Password / SSH_Password")
    return [v for c in root for v in c.attrib.values()]


CHECKS = {
    ".txt": check_txt, ".csv": check_csv, ".tsv": check_tsv, "app_config.json": check_json_generic,
    ".jsonl": check_jsonl, "k8s_secret.yaml": check_yaml_k8s, ".xml": check_xml, "report.ini": check_ini,
    "redis.conf": check_redis, ".properties": check_props, ".env": check_env, ".log": check_log, ".md": check_md,
    ".sql": check_sql, ".rdp": check_rdp, ".ovpn": check_ovpn, "wg0.conf": check_wg, "ssh_config": check_ssh,
    ".ora": check_tns, "odbc.ini": check_odbc, "cisco_core.cfg": check_cisco, "huawei_agg.cfg": check_huawei,
    "h3c_core.cfg": check_h3c, "h3c_v5_access.cfg": check_h3c, "fortigate_hq.conf": check_forti, ".reg": check_reg,
    ".plist": check_plist, ".ipynb": check_ipynb, ".har": check_har, "settle.postman_collection.json": check_postman,
    "openapi.yaml": check_openapi, "openapi.json": check_openapi, ".tf": check_tf, ".tfvars": check_tfvars,
    ".tfstate": check_tfstate, ".xsh": check_xsh, "db01.securecrt.ini": check_securecrt, ".mxtsessions": check_mxt,
    "MobaXterm.ini": check_mobaini, ".ncx": check_ncx,
}


# ---------------------------------------------------------------------------
# 算法本身的已知向量
# ---------------------------------------------------------------------------

def check_vectors():
    from .. import opsfmt as O
    ok(O.cisco_type9("hashcat", "2MJBozw/9R3UsU") == "$9$2MJBozw/9R3UsU$2lFhcKvpghcyw8deP25GOfyZaagyUOGBymkryvOdfo6",
       "向量: Cisco type 9 = hashcat 9300 示例哈希")
    ok(O.cisco_type8("hashcat", "TnGX/fE4KGHOVU") == "$8$TnGX/fE4KGHOVU$pEhnEvxrvaynpi8j4f.EMHr6M.FzU8xnZnBr/tJdFWk",
       "向量: Cisco type 8 = hashcat 9200 示例哈希")
    ok(O.fortigate_ak1("hashcat", bytes.fromhex("000102030405060708091011")) ==
       "AK1AAECAwQFBgcICRARNGqgeC3is8gv2xWWRony9NJnDgE=", "向量: FortiGate AK1 = hashcat 7000 示例哈希")
    ok(O.cisco_type7_encode("cisco", 8) == "0822455D0A16" and type7_decode("0822455D0A16") == "cisco",
       "向量: Cisco type 7 'cisco' = 0822455D0A16")
    k = bytes.fromhex("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4")
    u = bytes.fromhex("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c")
    ok(O.x25519(k, u).hex() == "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552",
       "向量: X25519 = RFC 7748 §5.2 测试向量 1")
    for pw, salt in (("Fake@2024", "abcd"), ("中文口令", "Zz9."), ("", "x"), ("a" * 40, "saltsalt")):
        ok(O.md5_crypt(pw, salt) == openssl(["passwd", "-1", "-salt", salt, pw]).decode().strip(),
           "向量: md5_crypt(%r) = openssl passwd -1" % pw[:10])
    r = random.Random(1)
    for pw in ("x", "Crt#Ora2024", "中文口令" * 5):
        ok(O.securecrt_v2_decrypt(O.securecrt_v2_encrypt(pw, r)) == pw and
           O.navicat_decrypt(O.navicat_encrypt(pw)) == pw and O.fortigate_enc_decrypt(O.fortigate_enc_encrypt(pw, r)) == pw
           and O.mobaxterm_decrypt(O.mobaxterm_encrypt(pw, "m"), "m") == pw
           and all(O.xshell_decrypt(O.xshell_encrypt(pw, v), v) == pw for v in (5.0, 5.1, 6.0, 7.0)),
           "往返: SecureCRT/Navicat/FortiGate ENC/MobaXterm/Xshell(5.0/5.1/6.0/7.0) 加解密 %r" % pw[:8])
    # textfmt 编码核心
    from .. import textfmt as T
    for enc, bom in (("utf-8", b""), ("utf-8-sig", codecs.BOM_UTF8), ("gbk", b""), ("gb18030", b""),
                     ("utf-16-le", codecs.BOM_UTF16_LE), ("utf-16-be", codecs.BOM_UTF16_BE)):
        b = T.encode_text("甲\r\n乙\r丙\n", enc, crlf=True)
        ok(b.startswith(bom) and T.decode_text(b, enc if not bom else None) == "甲\r\n乙\r\n丙\r\n",
           "编码核心: %s BOM=%r 换行统一为 CRLF" % (enc, bom))
    try:
        T.encode_text("x", "gbk", bom=True)
        ok(False, "gbk 带 BOM 应报错")
    except ValueError:
        ok(True, "编码核心: gbk + bom=True 被拒绝")


def check_libreoffice(root: Path):
    so = shutil.which("soffice")
    if not so:
        ok(True, "LibreOffice 不可用，跳过")
        return
    out = OUT_ROOT / "lo"
    out.mkdir(exist_ok=True)
    for f in ("staff_accounts.csv", "enc_utf16le.txt"):
        subprocess.run([so, "-env:UserInstallation=file:///tmp/lo_textfmt", "--headless", "--convert-to", "pdf",
                        "--outdir", str(out), str(root / "textfmt" / f)], capture_output=True, timeout=180)
        pdf = out / (Path(f).stem + ".pdf")
        txt = subprocess.run(["pdftotext", str(pdf), "-"], capture_output=True).stdout.decode() if pdf.exists() else ""
        ok("张三" in txt and "13800138000" in txt, "LibreOffice: %s → PDF，pdftotext 抽出中文与手机号" % f)


def check_external(root: Path):
    """容器里若有 PyYAML / Ruby Psych / xmllint，额外交叉验证（仅验证用，不是 fmtkit 运行依赖）。"""
    d = root / "textfmt"
    other = json.loads((d / "openapi.json").read_text("utf-8"))
    try:
        import yaml  # noqa
        y1 = yaml.safe_load((d / "openapi.yaml").read_text("utf-8"))
        y2 = yaml.safe_load((d / "k8s_secret.yaml").read_text("utf-8"))
        ok(y1 == other and y2["stringData"]["REDIS_PASSWORD"] == "yes" and y2["ports"] == [3306, 6379],
           "PyYAML %s safe_load：openapi.yaml == openapi.json，'yes' 未被当作布尔" % yaml.__version__)
        from .. import textfmt as T
        tricky = {"a": ["yes", "No", "on", "null", "~", "1.0", "0x1F", "012", "1e3", "2024-05-20", "a: b", "#x",
                        "- x", " lead", "trail ", "多行\n文本", "tab\tx", "@at", "!bang", "*star", "&amp",
                        "%pct", "", "true", "\u2028sep", "😀", "key: [1]"],
                  "nested": [[1, [2, []]], {}, {"k": {}}], "n": None, "f": -1.5, "inf": float("inf"),
                  "中文键": "值", "quoted key: x": 1, "y": True}
        ok(yaml.safe_load(T.yaml_dump(tricky)) == tricky, "PyYAML：yaml_dump 对 27 个易歧义字符串 / 嵌套空容器往返一致")
        ok(yaml_parse(T.yaml_dump(tricky)) == tricky, "独立 YAML 子集解析：同一易歧义数据往返一致")
    except ImportError:
        ok(True, "PyYAML 不可用，跳过")
    if shutil.which("ruby"):
        r = subprocess.run(["ruby", "-ryaml", "-rjson", "-e", "print JSON.generate(YAML.safe_load(File.read(ARGV[0])))",
                            str(d / "openapi.yaml")], capture_output=True)
        ok(r.returncode == 0 and json.loads(r.stdout) == other, "Ruby Psych YAML.safe_load：openapi.yaml == openapi.json")
    if shutil.which("xmllint"):
        for f in ("web.config.xml", "connections.ncx", "wifi_profile_xml.plist"):
            r = subprocess.run(["xmllint", "--noout", str(d / f)], capture_output=True)
            ok(r.returncode == 0, "xmllint --noout %s 良构" % f)
    if shutil.which("jq"):
        for f in ("analysis.ipynb", "sso_login.har", "settle.postman_collection.json", "terraform.tfstate"):
            r = subprocess.run(["jq", "-e", ".", str(d / f)], capture_output=True)
            ok(r.returncode == 0, "jq 解析 %s" % f)


OUT_ROOT = DEFAULT_OUT


def main():
    global OUT_ROOT
    if len(sys.argv) > 1:
        OUT_ROOT = Path(sys.argv[1])
    OUT_ROOT.mkdir(parents=True, exist_ok=True)
    a = generate(OUT_ROOT / "run_a")
    b = generate(OUT_ROOT / "run_b")
    fa = sorted(p.relative_to(OUT_ROOT / "run_a") for p in (OUT_ROOT / "run_a").rglob("*") if p.is_file())
    fb = sorted(p.relative_to(OUT_ROOT / "run_b") for p in (OUT_ROOT / "run_b").rglob("*") if p.is_file())
    same = fa == fb and all((OUT_ROOT / "run_a" / p).read_bytes() == (OUT_ROOT / "run_b" / p).read_bytes() for p in fa)
    ok(same, "确定性: 同一种子两次运行，%d 个文件（含 manifest.json）逐字节相同" % len(fa))
    check_vectors()
    check_all(OUT_ROOT / "run_a", a)
    check_libreoffice(OUT_ROOT / "run_a")
    check_external(OUT_ROOT / "run_a")
    man = json.loads((OUT_ROOT / "run_a" / "manifest.json").read_text("utf-8"))
    from ..conventions import feature_codes, risk_codes, entity_types
    bad = [(e["path"], x) for e in man["files"] for x in e["features"] if x not in feature_codes()] + \
          [(e["path"], x) for e in man["files"] for x in e["risks"] if x not in risk_codes()] + \
          [(e["path"], p["type"]) for e in man["files"] for p in e["planted"] if p["type"] not in entity_types()]
    ok(not bad, "manifest: features/risks/planted 代码均来自 conventions 代码表 %s" % (bad[:5] if bad else ""))
    ok(all(e["planted"] for e in man["files"]), "manifest: 每个样本至少 1 个 planted")
    for r in RESULTS:
        print(r)
    print("\n共 %d 项检查，失败 %d 项；样本 %d 个，目录 %s" % (len(RESULTS) + len(FAIL), len(FAIL), len(man["files"]),
                                                    OUT_ROOT / "run_a"))
    for f in FAIL:
        print(f)
    sys.exit(1 if FAIL else 0)


if __name__ == "__main__":
    main()
