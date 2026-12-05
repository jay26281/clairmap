"""本机工具交叉验证（以 Windows 为主）：用系统自带组件和常见第三方工具读取生成的语料。

移植并扩展自桌面端的 _selftest_external.py。用法（在 testdata/tools 下）：

    python -m fmtkit._selftest.windows_check <语料目录（含 manifest.json）> [--only 名称,...] [--skip 名称,...] [-v]

检查项（找不到工具时记为跳过，不算失败）：
  7z         7-Zip `7z t`：zip / 7z / rar / tar / tgz / gz / bz2 / xz，加密包按候选口令逐个尝试
  tar        Windows 自带 tar.exe（bsdtar）解包；本机限制（不带 liblzma、ANSI 代码页转不了中文成员名）记为跳过
  openssl    私钥（含加密）、证书、p12 / pfx、证书链（-partial_chain -no_check_time）
  sshkeygen  OpenSSH 私钥（含加密）、公钥、authorized_keys、known_hosts（哈希主机名用 manifest 里的主机名查找）
  certutil   Windows CryptoAPI 读证书与 p12 / pfx
  opc        .NET System.IO.Packaging 打开 OOXML / vsdx，并核对包内关系指向的部件都存在
  gdi        System.Drawing（GDI+）解码 png / jpg / bmp / gif / tif，并核对真实格式与登记的一致
  edge       Edge 无头模式（Chromium 内置 libwebp）解码 webp，采样像素确认不是空白图
  pdf        Windows.Data.Pdf 打开 PDF（加密 PDF 按候选口令）、取页数并渲染第 1 页
  jet        32 位 Jet OLEDB 4.0 读 xls / et（微软自己的 BIFF8 读取器）
  richedit   .NET RichTextBox（RichEdit）读 rtf，统计埋设值出现在读出文字里的个数

候选口令：manifest 中全部 credential 埋设值，note / where 提到该文件的排在前面；某个工具试出的口令，
其他工具直接复用。结果为 (检查名, True / False / None, 说明)，None 表示跳过。有失败时退出码为 1。
"""
from __future__ import annotations

import argparse
import base64
import bz2
import collections
import getpass
import gzip
import html
import json
import lzma
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unicodedata
from pathlib import Path
from typing import Callable, Dict, List, Optional, Sequence, Tuple

Result = Tuple[str, Optional[bool], str]

ARCHIVES = ("zip", "7z", "rar", "tar", "tgz", "gz", "bz2", "xz")
CERTS = ("crt", "cer", "der", "pem")
P12 = ("p12", "pfx")
OOXML = ("docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "vsdx")
GDI_IMAGES = {"png": "png", "jpg": "jpeg", "bmp": "bmp", "gif": "gif", "tif": "tiff"}
CHECKS = ("7z", "tar", "openssl", "sshkeygen", "certutil", "opc", "gdi", "edge", "pdf", "jet", "richedit")


# ---------------------------------------------------------------------------
# 工具与进程
# ---------------------------------------------------------------------------

def _env(var: str, *parts: str) -> Optional[Path]:
    base = os.environ.get(var)
    return Path(base, *parts) if base else None


def find_tool(name: str) -> Optional[str]:
    """找外部工具：Windows 上先看固定安装位置（PortableGit / Git、7-Zip、System32、Edge），再看 PATH。"""
    fixed: List[Optional[Path]] = []
    if os.name == "nt":
        exe = name + ".exe"
        if name in ("openssl", "ssh-keygen"):
            fixed += [_env("LOCALAPPDATA", "Programs", "PortableGit", "usr", "bin", exe),
                      _env("ProgramFiles", "Git", "usr", "bin", exe)]
        elif name == "7z":
            fixed += [_env(v, "7-Zip", "7z.exe") for v in ("ProgramFiles", "ProgramW6432", "ProgramFiles(x86)")]
        elif name in ("tar", "certutil"):
            fixed.append(_env("SystemRoot", "System32", exe))
        elif name == "msedge":
            fixed += [_env(v, "Microsoft", "Edge", "Application", "msedge.exe")
                      for v in ("ProgramFiles(x86)", "ProgramFiles")]
    for p in fixed:
        if p is not None and p.is_file():
            return str(p)
    if name == "tar" and os.name != "nt":
        return shutil.which("bsdtar")
    return shutil.which(name)


def _run(args: Sequence, timeout: int = 120, cwd=None) -> subprocess.CompletedProcess:
    return subprocess.run([str(a) for a in args], capture_output=True, timeout=timeout, cwd=cwd,
                          stdin=subprocess.DEVNULL)


def _why(r: Optional[subprocess.CompletedProcess], limit: int = 200) -> str:
    if r is None:
        return "没有候选口令"
    t = (r.stderr or b"").decode("utf-8", "replace").strip() or (r.stdout or b"").decode("utf-8", "replace").strip()
    return " ".join(t.split())[-limit:] or "退出码 %d" % r.returncode


def _acp() -> str:
    if os.name != "nt":
        return "（非 Windows）"
    import ctypes
    return "cp%d" % ctypes.windll.kernel32.GetACP()


def _norm(s: str) -> str:
    return " ".join(unicodedata.normalize("NFC", s).split())


_PS_PRELUDE = "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false\n"


def _powershell(bits32: bool = False) -> Optional[str]:
    if os.name != "nt":
        return None
    if bits32:
        p = _env("SystemRoot", "SysWOW64", "WindowsPowerShell", "v1.0", "powershell.exe")
        return str(p) if p and p.is_file() else None
    return shutil.which("powershell")


def _run_ps(script: str, args: List[str], exe: str, timeout: int = 900) -> subprocess.CompletedProcess:
    # param(...) \u5fc5\u987b\u662f\u811a\u672c\u7684\u7b2c\u4e00\u6761\u8bed\u53e5\uff0c\u8f93\u51fa\u7f16\u7801\u7684\u8bbe\u7f6e\u653e\u5728\u5b83\u540e\u9762
    head, sep, body = script.lstrip().partition("\n")
    if not head.startswith("param("):
        head, sep, body = "", "", script
    text = head + sep + _PS_PRELUDE + body
    with tempfile.TemporaryDirectory(prefix="fmtkit-wc-") as td:
        sp = Path(td, "check.ps1")
        sp.write_bytes(("\ufeff" + text).replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-8"))
        return _run([exe, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", sp] + args,
                    timeout=timeout)


def _ps_lines(r: subprocess.CompletedProcess) -> Dict[int, Tuple[str, str]]:
    """PowerShell 脚本每处理一项输出一行 `OK|FAIL<TAB>说明<TAB>序号`。"""
    out = {}
    for line in r.stdout.decode("utf-8", "replace").splitlines():
        parts = line.lstrip("\ufeff").rstrip("\r").split("\t")
        if len(parts) == 3 and parts[2].isdigit():
            out[int(parts[2])] = (parts[0], parts[1])
    return out


def _ps_over(script: str, paths: List[Path], bits32: bool = False) -> Tuple[Dict[int, Tuple[str, str]], subprocess.CompletedProcess]:
    exe = _powershell(bits32)
    with tempfile.TemporaryDirectory(prefix="fmtkit-wc-") as td:
        lst = Path(td, "list.txt")
        lst.write_text("\n".join(str(p) for p in paths), encoding="utf-8")
        r = _run_ps(script, ["-List", str(lst)], exe)
    return _ps_lines(r), r


def _collect(name: str, files: list, lines: Dict[int, Tuple[str, str]], r, fmt_note: Callable = None) -> List[Result]:
    res = []
    for k, f in enumerate(files):
        if k not in lines:
            res.append(("%s %s" % (name, f["path"]), False, "PowerShell 没有输出结果：" + _why(r)))
            continue
        st, note = lines[k]
        ok = st == "OK"
        res.append(("%s %s" % (name, f["path"]), ok, fmt_note(f, note) if (ok and fmt_note) else note[:240]))
    return res


# ---------------------------------------------------------------------------
# 语料与候选口令
# ---------------------------------------------------------------------------

class Corpus:
    def __init__(self, root: Path):
        self.root = root
        self.manifest = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
        self.files = [f for f in self.manifest.get("files") or [] if isinstance(f, dict) and f.get("path")]
        self.creds: List[Tuple[str, str]] = []
        self.hosts: List[str] = []
        noted: List[str] = []
        for f in self.files:
            for p in f.get("planted") or []:
                v, t = p.get("value"), p.get("type")
                if not isinstance(v, str) or not v:
                    continue
                ctx = " ".join(str(p.get(k) or "") for k in ("where", "note"))
                if t == "credential":
                    self.creds.append((v, ctx))
                elif t in ("host", "ip", "domain") and not v.startswith("|1|"):
                    self.hosts.append(v)
                noted += re.findall(r"明文为\s*([^\s，；,;。]+)", str(p.get("note") or ""))
        self.hosts = list(dict.fromkeys(noted + self.hosts))
        self.found: Dict[str, str] = {}

    def of(self, fmts) -> list:
        return [f for f in self.files if f.get("format") in fmts]

    def path(self, f) -> Path:
        return self.root / f["path"]

    @staticmethod
    def encrypted(f) -> bool:
        return "password_required" in (f.get("features") or [])

    def candidates(self, f) -> List[str]:
        rp = f["path"]
        if rp in self.found:
            return [self.found[rp]]
        base = rp.rsplit("/", 1)[-1]
        first = [v for v, ctx in self.creds if rp in ctx or base in ctx]
        return list(dict.fromkeys(first + [v for v, _ in self.creds] + [""]))

    def try_passwords(self, f, make_cmd: Callable[[str], list],
                      ok: Callable = lambda r: r.returncode == 0) -> Tuple[bool, Optional[str], Optional[subprocess.CompletedProcess]]:
        last = None
        for pw in self.candidates(f):
            last = _run(make_cmd(pw))
            if ok(last):
                self.found[f["path"]] = pw
                return True, pw, last
        return False, None, last


# ---------------------------------------------------------------------------
# 压缩包
# ---------------------------------------------------------------------------

def check_7z(c: Corpus) -> List[Result]:
    exe = find_tool("7z")
    if not exe:
        return [("7z", None, "未找到 7-Zip（PATH 或 Program Files\\7-Zip\\7z.exe）")]
    res = []
    for f in c.of(ARCHIVES):
        p = c.path(f)

        def cmd(pw, p=p):
            return [exe, "t", "-bd", "-sccUTF-8", "-p" + pw, p]

        def good(r):
            return r.returncode == 0 and b"Everything is Ok" in r.stdout

        if c.encrypted(f):
            ok, pw, r = c.try_passwords(f, cmd, good)
            note = "口令 %r" % pw if ok else _why(r)
        else:
            r = _run(cmd(""))
            ok = good(r)
            note = "" if ok else _why(r)
        res.append(("7z t " + f["path"], ok, note))
    return res


def check_tar(c: Corpus) -> List[Result]:
    exe = find_tool("tar")
    if not exe:
        return [("tar", None, "未找到 bsdtar（Windows 为 C:\\Windows\\System32\\tar.exe）")]
    ver = _run([exe, "--version"]).stdout.decode("utf-8", "replace").strip()
    if "bsdtar" not in ver:
        return [("tar", None, "找到的 tar 不是 bsdtar：" + ver[:80])]
    libs = ver.split(" - ", 1)[-1]
    res = []
    for f in c.of(ARCHIVES):
        if c.encrypted(f):
            continue      # 加密包由 7-Zip 检查覆盖
        data = c.path(f).read_bytes()
        if f["format"] in ("gz", "bz2", "xz"):
            try:
                body = {"gz": gzip.decompress, "bz2": bz2.decompress, "xz": lzma.decompress}[f["format"]](data)
            except Exception as e:  # noqa: BLE001
                res.append(("tar -xf " + f["path"], False, "Python 解压失败：%s" % e))
                continue
            if body[257:262] != b"ustar":
                continue  # 单文件压缩不是归档，bsdtar 只解归档
        with tempfile.TemporaryDirectory(prefix="fmtkit-tar-") as td:
            arc = Path(td, "a." + f["format"])        # tar.exe 经 ANSI 代码页接收参数：复制到 ASCII 路径
            arc.write_bytes(data)
            out = Path(td, "x")
            out.mkdir()
            r = _run([exe, "-xf", arc, "-C", out], cwd=td)
            n = sum(1 for _ in out.rglob("*"))
            err = r.stderr.decode("utf-8", "replace")
            ok: Optional[bool] = r.returncode == 0 and n > 0
            note = "%d 项" % n if ok else " ".join(err.split())[:200]
            if not ok and "LZMA codec is unsupported" in err and "liblzma" not in ver:
                ok, note = None, "本机 bsdtar 不带 liblzma（%s），解不了 LZMA / LZMA2 的 7z；由 7-Zip 检查覆盖" % libs
            elif not ok and "unreadable filename" in err:
                ok, note = None, ("本机 ANSI 代码页 %s 转不了 UTF-8 中文成员名（中文 Windows 的 cp936 可以）；"
                                  "由 7-Zip 检查覆盖" % _acp())
            res.append(("tar -xf " + f["path"], ok, note))
    return res


# ---------------------------------------------------------------------------
# 密钥与证书
# ---------------------------------------------------------------------------

def _is_cert_file(data: bytes) -> bool:
    return b"-----BEGIN" not in data or b"CERTIFICATE-----" in data


def check_openssl(c: Corpus) -> List[Result]:
    ossl = find_tool("openssl")
    if not ossl:
        return [("openssl", None, "未找到 openssl")]
    v3 = b"OpenSSL 3" in _run([ossl, "version"]).stdout
    res = []
    for f in c.of(("key_pem",)):
        p = c.path(f)
        if c.encrypted(f):
            ok, pw, r = c.try_passwords(f, lambda pw, p=p: [ossl, "pkey", "-in", p, "-noout", "-passin", "pass:" + pw])
            note = "口令 %r" % pw if ok else _why(r)
        else:
            r = _run([ossl, "pkey", "-in", p, "-noout", "-passin", "pass:"])
            ok, note = r.returncode == 0, ("" if r.returncode == 0 else _why(r))
        res.append(("openssl pkey " + f["path"], ok, note))
    for f in c.of(CERTS):
        p = c.path(f)
        data = p.read_bytes()
        if not _is_cert_file(data):
            continue
        pem = b"-----BEGIN" in data
        r = _run([ossl, "x509", "-in", p, "-noout", "-subject"] + ([] if pem else ["-inform", "DER"]))
        res.append(("openssl x509 " + f["path"], r.returncode == 0, "" if r.returncode == 0 else _why(r)))
        if pem and data.count(b"-----BEGIN CERTIFICATE-----") >= 2:
            res.append(_verify_chain(ossl, f, data))
    for f in c.of(P12):
        p = c.path(f)
        ok, pw, r = c.try_passwords(
            f, lambda pw, p=p: [ossl, "pkcs12", "-in", p, "-passin", "pass:" + pw, "-noenc" if v3 else "-nodes", "-info"],
            lambda r: r.returncode == 0 and b"BEGIN CERTIFICATE" in r.stdout)
        res.append(("openssl pkcs12 " + f["path"], ok, ("MAC 与解密通过，口令 %r" % pw) if ok else _why(r)))
    return res


def _verify_chain(ossl: str, f, data: bytes) -> Result:
    blocks = re.findall(rb"-----BEGIN CERTIFICATE-----.+?-----END CERTIFICATE-----", data, re.S)
    with tempfile.TemporaryDirectory(prefix="fmtkit-chain-") as td:
        leaf, anchor = Path(td, "leaf.pem"), Path(td, "anchor.pem")
        leaf.write_bytes(blocks[0] + b"\n")
        anchor.write_bytes(blocks[-1] + b"\n")
        args = [ossl, "verify", "-partial_chain", "-no_check_time", "-CAfile", anchor]
        if len(blocks) > 2:
            mid = Path(td, "mid.pem")
            mid.write_bytes(b"\n".join(blocks[1:-1]) + b"\n")
            args += ["-untrusted", mid]
        r = _run(args + [leaf])
    ok = r.returncode == 0
    return ("openssl verify " + f["path"], ok, "%d 张证书的链签名有效" % len(blocks) if ok else _why(r))


def check_sshkeygen(c: Corpus) -> List[Result]:
    sk = find_tool("ssh-keygen")
    if not sk:
        return [("ssh-keygen", None, "未找到 ssh-keygen")]
    res = []
    with tempfile.TemporaryDirectory(prefix="fmtkit-sk-") as td:
        for k, f in enumerate(c.of(("key_openssh",))):
            p = Path(td, "key%d" % k)                   # 复制到 ASCII 路径并收紧权限，避免 ssh-keygen 拒绝
            p.write_bytes(c.path(f).read_bytes())
            os.chmod(p, 0o600)
            if os.name == "nt":
                # Python 3.12 起 TemporaryDirectory 的 ACL 带 OWNER RIGHTS 等条目，Win32-OpenSSH 会以 bad permissions 拒绝；
                # 把副本的 ACL 收紧为只授当前用户（去掉继承）
                subprocess.run(["icacls", str(p), "/inheritance:r", "/grant:r", "%s:F" % getpass.getuser()],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
            if c.encrypted(f):
                ok, pw, r = c.try_passwords(f, lambda pw, p=p: [sk, "-y", "-P", pw, "-f", p])
                note = "口令 %r" % pw if ok else _why(r)
            else:
                r = _run([sk, "-y", "-P", "", "-f", p])
                ok, note = r.returncode == 0, ("" if r.returncode == 0 else _why(r))
            res.append(("ssh-keygen -y " + f["path"], ok, note))
    for f in c.of(("ssh_pub", "authorized_keys")):
        r = _run([sk, "-l", "-f", c.path(f)])
        n = len(r.stdout.decode("utf-8", "replace").splitlines())
        res.append(("ssh-keygen -l " + f["path"], r.returncode == 0 and n > 0,
                    "%d 个公钥" % n if r.returncode == 0 else _why(r)))
    for f in c.of(("known_hosts",)):
        res += _known_hosts(sk, c, f)
    return res


def _known_hosts(sk: str, c: Corpus, f) -> List[Result]:
    p = c.path(f)
    vals = [x["value"] for x in f.get("planted") or [] if x.get("type") in ("host", "ip", "domain")]
    res = []
    for v in vals:
        if v.startswith("|1|"):
            hit = None
            for h in c.hosts[:400]:
                r = _run([sk, "-F", h, "-f", p])
                if r.returncode == 0 and v in r.stdout.decode("utf-8", "replace"):
                    hit = h
                    break
            res.append(("ssh-keygen -F（哈希）" + f["path"], hit is not None,
                        "对上明文主机 %s" % hit if hit else
                        "manifest 中没有能对上 %s… 的主机名（哈希条目要在 note 里写\"明文为 主机名\"）" % v[:16]))
        else:
            r = _run([sk, "-F", v, "-f", p])
            ok = r.returncode == 0 and bool(r.stdout.strip())
            res.append(("ssh-keygen -F %s %s" % (v, f["path"]), ok, "" if ok else (_why(r) if r.stderr else "找不到该主机")))
    if not vals:
        res.append(("ssh-keygen -F " + f["path"], None, "manifest 没有登记主机，跳过"))
    return res


def check_certutil(c: Corpus) -> List[Result]:
    cu = find_tool("certutil") if os.name == "nt" else None
    if not cu:
        return [("certutil", None, "不是 Windows 或未找到 certutil.exe")]
    res = []
    for f in c.of(CERTS):
        p = c.path(f)
        if not _is_cert_file(p.read_bytes()):
            continue
        r = _run([cu, "-dump", p])
        res.append(("certutil -dump " + f["path"], r.returncode == 0, "" if r.returncode == 0 else _why(r)))
    for f in c.of(P12):
        p = c.path(f)
        ok, pw, r = c.try_passwords(f, lambda pw, p=p: [cu, "-dump", "-p", pw, p])
        res.append(("certutil -dump " + f["path"], ok, "口令 %r" % pw if ok else _why(r)))
    return res


# ---------------------------------------------------------------------------
# Office 包、图片、PDF、xls、rtf（PowerShell）
# ---------------------------------------------------------------------------

_PS_OPC = r"""
param([string]$List)
Add-Type -AssemblyName WindowsBase
$rootUri = New-Object System.Uri('/', [System.UriKind]::Relative)
$k = 0
foreach ($p in [System.IO.File]::ReadAllLines($List, [System.Text.Encoding]::UTF8)) {
  try {
    $pkg = [System.IO.Packaging.Package]::Open($p, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read)
    try {
      $n = 0; $nr = 0
      foreach ($part in $pkg.GetParts()) {
        $n++
        if ($part.ContentType -ne 'application/vnd.openxmlformats-package.relationships+xml') {
          foreach ($r in $part.GetRelationships()) {
            $nr++
            if ($r.TargetMode -eq 'Internal') {
              $u = [System.IO.Packaging.PackUriHelper]::ResolvePartUri($part.Uri, $r.TargetUri)
              if (-not $pkg.PartExists($u)) { throw ('relationship target missing: ' + $u) }
            }
          }
        }
      }
      foreach ($r in $pkg.GetRelationships()) {
        $nr++
        if ($r.TargetMode -eq 'Internal') {
          $u = [System.IO.Packaging.PackUriHelper]::ResolvePartUri($rootUri, $r.TargetUri)
          if (-not $pkg.PartExists($u)) { throw ('package relationship target missing: ' + $u) }
        }
      }
      Write-Output ("OK`t" + $n + ' parts, ' + $nr + " rels`t" + $k)
    } finally { $pkg.Close() }
  } catch { Write-Output ("FAIL`t" + ($_.Exception.Message -replace '\s+', ' ') + "`t" + $k) }
  $k++
}
"""


def check_opc(c: Corpus) -> List[Result]:
    files = [f for f in c.of(OOXML) if not c.encrypted(f)]    # 加密的 OOXML 是 CFB 容器，不是 OPC 包
    if not files:
        return []
    if not _powershell():
        return [(".NET Package.Open", None, "没有 PowerShell")]
    lines, r = _ps_over(_PS_OPC, [c.path(f) for f in files])
    return _collect(".NET Package.Open", files, lines, r)


_PS_GDI = r"""
param([string]$List)
Add-Type -AssemblyName System.Drawing
$names = @{ 'b96b3caf-0728-11d3-9d7b-0000f81ef32e' = 'png'; 'b96b3cae-0728-11d3-9d7b-0000f81ef32e' = 'jpeg';
            'b96b3cab-0728-11d3-9d7b-0000f81ef32e' = 'bmp'; 'b96b3cb0-0728-11d3-9d7b-0000f81ef32e' = 'gif';
            'b96b3cb1-0728-11d3-9d7b-0000f81ef32e' = 'tiff' }
$k = 0
foreach ($p in [System.IO.File]::ReadAllLines($List, [System.Text.Encoding]::UTF8)) {
  try {
    $img = [System.Drawing.Image]::FromFile($p)
    try {
      $fmt = $names[$img.RawFormat.Guid.ToString()]
      if (-not $fmt) { $fmt = $img.RawFormat.Guid.ToString() }
      Write-Output ("OK`t" + $fmt + ' ' + $img.Width + 'x' + $img.Height + "`t" + $k)
    } finally { $img.Dispose() }
  } catch { Write-Output ("FAIL`t" + ($_.Exception.Message -replace '\s+', ' ') + "`t" + $k) }
  $k++
}
"""


def check_gdi(c: Corpus) -> List[Result]:
    files = c.of(tuple(GDI_IMAGES))
    if not files:
        return []
    if not _powershell():
        return [("System.Drawing", None, "没有 PowerShell")]
    lines, r = _ps_over(_PS_GDI, [c.path(f) for f in files])
    res = _collect("System.Drawing 解码", files, lines, r)
    for k, (f, (name, ok, note)) in enumerate(zip(files, res)):
        if ok and note.split(" ", 1)[0] != GDI_IMAGES[f["format"]]:
            res[k] = (name, False, "GDI+ 识别为 %s，manifest 登记为 %s" % (note.split(" ", 1)[0], f["format"]))
    return res


_EDGE_HTML = """<!doctype html>
<html><head><meta charset="utf-8"></head><body>
{IMGS}
<script>
window.addEventListener('load', () => {
  for (const i of document.querySelectorAll('img.t')) {
    let r = 'FAIL 解码失败';
    try {
      if (i.complete && i.naturalWidth > 0) {
        const c = document.createElement('canvas');
        c.width = i.naturalWidth; c.height = i.naturalHeight;
        const g = c.getContext('2d');
        g.drawImage(i, 0, 0);
        const d = g.getImageData(0, 0, c.width, c.height).data;
        const colors = new Set();
        for (let p = 0; p < d.length; p += 4 * 97) colors.add((d[p] << 16) | (d[p + 1] << 8) | d[p + 2]);
        r = (colors.size > 1 ? 'OK ' : 'FAIL 空白图 ') + i.naturalWidth + 'x' + i.naturalHeight + ' 采样颜色 ' + colors.size;
      }
    } catch (e) { r = 'FAIL ' + e; }
    i.setAttribute('data-result', r);
  }
});
</script></body></html>
"""


def check_edge(c: Corpus) -> List[Result]:
    files = c.of(("webp",))
    if not files:
        return []
    exe = find_tool("msedge")
    if not exe:
        return [("Edge 解码 webp", None, "未找到 msedge.exe")]
    td = tempfile.mkdtemp(prefix="fmtkit-edge-")
    try:
        imgs = "\n".join('<img class="t" data-k="%d" src="%s">' % (k, html.escape(c.path(f).resolve().as_uri()))
                         for k, f in enumerate(files))
        page = Path(td, "check.html")
        page.write_text(_EDGE_HTML.replace("{IMGS}", imgs), encoding="utf-8")
        r = _run([exe, "--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check",
                  "--disable-extensions", "--disable-sync", "--disable-background-networking",
                  "--disable-component-update", "--user-data-dir=" + str(Path(td, "profile")),
                  "--allow-file-access-from-files", "--dump-dom", page.as_uri()], timeout=180)
    finally:
        shutil.rmtree(td, ignore_errors=True)
    found = dict(re.findall(r'data-k="(\d+)"[^>]*data-result="([^"]*)"', r.stdout.decode("utf-8", "replace")))
    res = []
    for k, f in enumerate(files):
        v = html.unescape(found.get(str(k), "FAIL Edge 没有输出结果：" + _why(r)))
        res.append(("Edge 解码 " + f["path"], v.startswith("OK"), v.split(" ", 1)[-1]))
    return res


_PS_PDF = r"""
param([string]$Json)
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Storage.StorageFile,Windows.Storage,ContentType=WindowsRuntime]
$null = [Windows.Data.Pdf.PdfDocument,Windows.Data.Pdf,ContentType=WindowsRuntime]
$null = [Windows.Storage.Streams.InMemoryRandomAccessStream,Windows.Storage.Streams,ContentType=WindowsRuntime]
$ext = [System.WindowsRuntimeSystemExtensions].GetMethods()
$asTaskOp = ($ext | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
$asTaskAct = ($ext | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' })[0]
function Await($op, [Type]$t) { $task = $asTaskOp.MakeGenericMethod($t).Invoke($null, @($op)); $task.Wait(-1) | Out-Null; $task.Result }
function AwaitAction($op) { $task = $asTaskAct.Invoke($null, @($op)); $task.Wait(-1) | Out-Null }
function Msg($e) { $m = $e.Exception.Message; if ($e.Exception.InnerException) { $m = $e.Exception.InnerException.Message }; return ($m -replace '\s+', ' ') }
$items = [System.IO.File]::ReadAllText($Json, [System.Text.Encoding]::UTF8) | ConvertFrom-Json
$k = 0
foreach ($it in $items) {
  try {
    $f = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($it.path)) ([Windows.Storage.StorageFile])
    $d = $null; $used = ''; $last = ''
    if (@($it.passwords).Count -eq 0) {
      $d = Await ([Windows.Data.Pdf.PdfDocument]::LoadFromFileAsync($f)) ([Windows.Data.Pdf.PdfDocument])
    } else {
      $j = 0
      foreach ($pw in @($it.passwords)) {
        try { $d = Await ([Windows.Data.Pdf.PdfDocument]::LoadFromFileAsync($f, [string]$pw)) ([Windows.Data.Pdf.PdfDocument]); $used = " pw#$j"; break }
        catch { $last = Msg $_ }
        $j++
      }
    }
    if ($d -eq $null) { Write-Output ("FAIL`t" + $last + "`t" + $k) }
    else {
      $page = $d.GetPage(0)
      $st = New-Object Windows.Storage.Streams.InMemoryRandomAccessStream
      AwaitAction ($page.RenderToStreamAsync($st))
      Write-Output ("OK`t" + $d.PageCount + ' pages, page1 ' + $st.Size + ' bytes' + $used + "`t" + $k)
      $st.Dispose(); $page.Dispose()
    }
  } catch { Write-Output ("FAIL`t" + (Msg $_) + "`t" + $k) }
  $k++
}
"""


def check_pdf(c: Corpus) -> List[Result]:
    files = c.of(("pdf",))
    if not files:
        return []
    if not _powershell():
        return [("Windows.Data.Pdf", None, "没有 PowerShell")]
    items = [{"path": str(c.path(f).resolve()), "passwords": c.candidates(f) if c.encrypted(f) else []} for f in files]
    with tempfile.TemporaryDirectory(prefix="fmtkit-wc-") as td:
        js = Path(td, "items.json")
        js.write_text(json.dumps(items, ensure_ascii=False), encoding="utf-8")
        r = _run_ps(_PS_PDF, ["-Json", str(js)], _powershell())
    lines = _ps_lines(r)

    def note(f, n):
        m = re.search(r" pw#(\d+)$", n)
        if m:
            pw = items[files.index(f)]["passwords"][int(m.group(1))]
            c.found[f["path"]] = pw
            return n[:m.start()] + "，口令 %r" % pw
        return n

    return _collect("Windows.Data.Pdf", files, lines, r, note)


_PS_JET = r"""
param([string]$Json)
$items = [System.IO.File]::ReadAllText($Json, [System.Text.Encoding]::UTF8) | ConvertFrom-Json
$k = 0
foreach ($it in @($items)) {
  try {
    $cs = "Provider=Microsoft.Jet.OLEDB.4.0;Data Source=" + $it.path + ";Extended Properties='Excel 8.0;HDR=NO;IMEX=1'"
    $c = New-Object System.Data.OleDb.OleDbConnection($cs); $c.Open()
    try {
      $sb = New-Object System.Text.StringBuilder
      $parts = @()
      foreach ($s in @($it.sheets)) {
        $done = $false; $err = ''
        foreach ($q in @(('[' + $s + '$]'), ('`' + $s + '$`'))) {
          try {
            $cmd = $c.CreateCommand(); $cmd.CommandText = 'SELECT * FROM ' + $q
            $rd = $cmd.ExecuteReader(); $n = 0
            while ($rd.Read()) { $n++; for ($i = 0; $i -lt $rd.FieldCount; $i++) { [void]$sb.Append([string]$rd.GetValue($i)).Append("`n") } }
            $rd.Close()
            $parts += ($s + '=' + $n); $done = $true; break
          } catch { $err = ($_.Exception.Message -replace '\s+', ' ') }
        }
        if (-not $done) { $parts += ($s + '=ERR ' + $err) }
      }
      $all = ($parts -join '; ') + "`n" + $sb.ToString()
      Write-Output ("OK`t" + [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($all)) + "`t" + $k)
    } finally { $c.Close() }
  } catch { Write-Output ("FAIL`t" + ($_.Exception.Message -replace '\s+', ' ') + "`t" + $k) }
  $k++
}
"""

_SHEET_STATE = {0: "", 1: "（隐藏）", 2: "（深度隐藏）"}


def _biff_sheets(data: bytes) -> List[Tuple[str, int]]:
    """从 xls / et 的 Workbook 流读 BOUNDSHEET 记录，返回 [(工作表名, 可见性 0/1/2)]，只含普通工作表。"""
    import struct
    from .. import extract as X
    streams = X.CFB(data).streams
    wb = streams.get("Workbook") or streams.get("Book") or b""
    out, pos = [], 0
    while pos + 4 <= len(wb):
        rt, ln = struct.unpack_from("<HH", wb, pos)
        body = wb[pos + 4:pos + 4 + ln]
        pos += 4 + ln
        if rt == 0x0085 and len(body) >= 8:          # BOUNDSHEET8
            cch, high = body[6], body[7] & 1
            raw = body[8:8 + cch * (2 if high else 1)]
            if body[5] == 0:                          # 0 = 工作表（不含图表、宏表）
                out.append((raw.decode("utf-16-le" if high else "latin-1"), body[4] & 3))
        elif rt == 0x000A:                            # 全局子流的 EOF：工作表清单到此为止
            break
    return out


def check_jet(c: Corpus) -> List[Result]:
    files = [f for f in c.of(("xls", "et")) if not c.encrypted(f)]
    if not files:
        return []
    if not _powershell(bits32=True):
        return [("Jet OLEDB", None, "没有 32 位 PowerShell（Jet 4.0 只有 32 位）")]
    res: List[Result] = []
    with tempfile.TemporaryDirectory(prefix="fmtkit-jet-") as td:
        # Jet 经 ANSI 代码页处理路径，中文路径会找不到：复制到 ASCII 文件名（扩展名统一为 .xls）。
        # Jet 的表清单不列隐藏工作表，所以工作表名从 BOUNDSHEET 记录读出后逐个查询。
        items, sheets = [], []
        for k, f in enumerate(files):
            data = c.path(f).read_bytes()
            p = Path(td, "book%d.xls" % k)
            p.write_bytes(data)
            try:
                sh = _biff_sheets(data)
            except Exception as e:  # noqa: BLE001
                sh = []
                res.append(("Jet OLEDB 读取 " + f["path"], False, "读不出工作表清单：%s" % e))
            sheets.append(sh)
            items.append({"path": str(p), "sheets": [n for n, _ in sh]})
        js = Path(td, "items.json")
        js.write_text(json.dumps(items, ensure_ascii=False), encoding="utf-8")
        r = _run_ps(_PS_JET, ["-Json", str(js)], _powershell(bits32=True))
    lines = _ps_lines(r)
    for k, f in enumerate(files):
        if not sheets[k]:
            continue
        st, info = lines.get(k, ("FAIL", "PowerShell 没有输出结果：" + _why(r)))
        if st != "OK":
            res.append(("Jet OLEDB 读取 " + f["path"], False, info[:240]))
            continue
        summary, _, cells = base64.b64decode(info).decode("utf-8", "replace").partition("\n")
        text = _norm(cells)
        vals = [p["value"] for p in f.get("planted") or [] if isinstance(p.get("value"), str)]
        hit = [v for v in vals if _norm(v) in text]
        state = dict(sheets[k])
        shown, errs = [], []
        for part in summary.split("; "):
            name, _, rows = part.partition("=")
            if rows.startswith("ERR") and "not a valid name" in rows:
                rows = "跳过（Jet 不接受这个表名）"
            elif rows.startswith("ERR"):
                errs.append(name)
            else:
                rows += " 行"
            shown.append("%s%s %s" % (name, _SHEET_STATE.get(state.get(name, 0), ""), rows))
        shown = "；".join(shown)
        ok = not errs and (bool(hit) or not vals)
        note = "%s；埋设值 %d/%d 在单元格里" % (shown, len(hit), len(vals))
        miss = [v for v in vals if v not in hit]
        if miss:
            note += "（不在单元格里的：%s；文档属性、批注、定义名称属正常）" % "、".join(miss[:5])
        res.append(("Jet OLEDB 读取 " + f["path"], ok, note))
    return res


_PS_RTF = r"""
param([string]$List)
Add-Type -AssemblyName System.Windows.Forms
$k = 0
foreach ($p in [System.IO.File]::ReadAllLines($List, [System.Text.Encoding]::UTF8)) {
  $rtb = New-Object System.Windows.Forms.RichTextBox
  try {
    $rtb.LoadFile($p, [System.Windows.Forms.RichTextBoxStreamType]::RichText)
    Write-Output ("OK`t" + [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($rtb.Text)) + "`t" + $k)
  } catch { Write-Output ("FAIL`t" + ($_.Exception.Message -replace '\s+', ' ') + "`t" + $k) }
  finally { $rtb.Dispose() }
  $k++
}
"""


def check_richedit(c: Corpus) -> List[Result]:
    files = c.of(("rtf",))
    if not files:
        return []
    if not _powershell():
        return [("RichEdit", None, "没有 PowerShell")]
    lines, r = _ps_over(_PS_RTF, [c.path(f) for f in files])
    res = []
    for k, f in enumerate(files):
        st, info = lines.get(k, ("FAIL", "PowerShell 没有输出结果：" + _why(r)))
        if st != "OK":
            res.append(("RichEdit 读取 " + f["path"], False, info[:240]))
            continue
        text = _norm(base64.b64decode(info).decode("utf-8", "replace"))
        vals = [p["value"] for p in f.get("planted") or [] if isinstance(p.get("value"), str)]
        hit = [v for v in vals if _norm(v) in text]
        miss = [v for v in vals if v not in hit]
        ok = bool(hit) or not vals
        note = "读出 %d 字；埋设值 %d/%d 在正文里" % (len(text), len(hit), len(vals))
        if miss:
            note += "（不在 RichEdit 正文里的：%s；批注、文档属性、隐藏文字属正常）" % "、".join(miss[:5])
        res.append(("RichEdit 读取 " + f["path"], ok, note))
    return res


# ---------------------------------------------------------------------------
# 汇总
# ---------------------------------------------------------------------------

RUNNERS: Dict[str, Callable[[Corpus], List[Result]]] = {
    "7z": check_7z, "tar": check_tar, "openssl": check_openssl, "sshkeygen": check_sshkeygen,
    "certutil": check_certutil, "opc": check_opc, "gdi": check_gdi, "edge": check_edge, "pdf": check_pdf,
    "jet": check_jet, "richedit": check_richedit,
}


def run_all(root: Path, only: Sequence[str] = (), skip: Sequence[str] = ()) -> Dict[str, List[Result]]:
    c = Corpus(root)
    out: Dict[str, List[Result]] = collections.OrderedDict()
    for name in CHECKS:
        if (only and name not in only) or name in skip:
            continue
        try:
            out[name] = RUNNERS[name](c)
        except Exception as e:  # noqa: BLE001 - 单项异常记为失败，不影响其他检查
            out[name] = [(name, False, "%s: %s" % (type(e).__name__, e))]
    return out


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(prog="python -m fmtkit._selftest.windows_check",
                                 description="用本机工具（7-Zip、bsdtar、openssl、ssh-keygen、certutil、.NET、GDI+、Edge、"
                                             "Windows.Data.Pdf、Jet、RichEdit）交叉验证语料")
    ap.add_argument("corpus", help="语料目录（含 manifest.json）")
    ap.add_argument("--only", default="", help="只跑这些检查，逗号分隔：" + ",".join(CHECKS))
    ap.add_argument("--skip", default="", help="跳过这些检查，逗号分隔")
    ap.add_argument("-v", "--verbose", action="store_true", help="逐项列出全部结果")
    a = ap.parse_args(argv)
    only = [x for x in a.only.split(",") if x]
    skip = [x for x in a.skip.split(",") if x]
    bad = [x for x in only + skip if x not in CHECKS]
    if bad:
        ap.error("未知检查：%s" % ", ".join(bad))
    results = run_all(Path(a.corpus), only, skip)
    print("%-12s %6s %6s %6s" % ("检查", "通过", "失败", "跳过"))
    fails, skips = [], []
    for name, rs in results.items():
        p = sum(1 for r in rs if r[1] is True)
        fl = [r for r in rs if r[1] is False]
        sk = [r for r in rs if r[1] is None]
        fails += fl
        skips += sk
        print("%-12s %6d %6d %6d" % (name, p, len(fl), len(sk)))
        if a.verbose:
            for r in rs:
                print("    %s  %s  %s" % ({True: "通过", False: "失败", None: "跳过"}[r[1]], r[0], r[2]))
    for r in skips:
        print("跳过  %s：%s" % (r[0], r[2]))
    for r in fails:
        print("失败  %s：%s" % (r[0], r[2]))
    total = sum(len(rs) for rs in results.values())
    print("合计 %d 项：失败 %d，跳过 %d" % (total, len(fails), len(skips)))
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
