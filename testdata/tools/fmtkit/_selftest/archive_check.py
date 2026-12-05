"""archive 与 kdbx 模块独立验证：python3 -m fmtkit._selftest.archive_check [输出目录]

archive：
  * 确定性：同一种子两次生成逐字节一致
  * zip：独立的原始结构解析器（EOCD → 中央目录 → 本地头）核对字段一致、CRC、flag；zlib 独立解压；
    ZipCrypto 用另一份独立实现（基于 zlib.crc32）解密并核对校验字节；Python zipfile 完整读出（pwd=）并 testzip；
    unzip -t / unzip -P / LC_ALL=C.UTF-8 unzip -O cp936 交叉验证
  * GBK 名 zip：中央目录与本地头 flag 均无 0x800、名称字节为 cp936、made-by 主机为 MS-DOS
  * tar/tgz/gz/bz2/xz：tarfile/gzip/bz2/lzma 读回；GNU tar、gzip、bzip2、xz 命令行交叉验证；
    tar 的 mtime/uid/gid/uname/gname 固定；gzip 头 MTIME / FNAME 字段检查
  * extract_texts 递归解开后包含所有埋设值与测试标记
  * 7z：Linux 上用一个"假 bsdtar"脚本检查命令行、工作目录、中间 tar 内容与错误处理，
    并确认 GNU tar 被正确判为不可用（ToolUnavailable）；Windows 上改用系统 tar.exe 真实生成，再用 7-Zip 测试
  * rar：独立读取器还原成员、改坏字节报结构错误、7-Zip 测试
  * 本机缺少的命令行工具（GNU tar、Info-ZIP unzip、gzip / bzip2 / xz）记为 SKIP，不算失败
kdbx：
  * read_kdbx 还原 XML 与明文口令；错误口令被拒绝
  * Salsa20 用 ECRYPT 测试向量验证
  * 用 openssl（AES-256-ECB 做 KDF、AES-256-CBC 解密负载）+ gzip 命令行独立解开，核对 StreamStartBytes、
    HashedBlockStream、HeaderHash 与 Salsa20 保护值
"""
from __future__ import annotations

import base64
import bz2
import datetime as _dt
import gzip
import hashlib
import io
import json
import lzma
import os
import random
import shutil
import struct
import subprocess
import sys
import tarfile
import xml.etree.ElementTree as ET
import zipfile
import zlib
from pathlib import Path

from ..common import TEST_MARKER
from .. import archive as A
from .. import kdbx as K
from . import archive as st
from . import kdbx as stk

OUT = Path(sys.argv[1] if len(sys.argv) > 1 else
           "/tmp/claude-0/-home-user/9d41a253-5120-552e-883a-71dc305eb2e7/scratchpad/archive")
FAIL = []


def check(cond, msg):
    print(("  ok   " if cond else "  FAIL ") + msg)
    if not cond:
        FAIL.append(msg)


def skip(msg):
    """本机缺少对应工具（或工具不是预期的实现）时跳过，不计入失败。"""
    print("  SKIP " + msg)


def _gnu_tar() -> bool:
    if not shutil.which("tar"):
        return False
    return "GNU tar" in run(["tar", "--version"])[1]


# ---------------------------------------------------------------------------
# 独立 zip 解析 / ZipCrypto 解密
# ---------------------------------------------------------------------------

class IndepZipCrypto:
    """独立的 ZipCrypto 实现：CRC 单字节更新用 zlib.crc32 推导（不依赖 archive.py 的表）。"""

    def __init__(self, pwd: bytes):
        self.k = [305419896, 591751049, 878082192]
        for c in pwd:
            self.upd(c)

    @staticmethod
    def crc1(crc, b):
        # zlib.crc32(x, v) = ~U(~v, x)，于是 U(c, b) = ~crc32(b, ~c)
        return (~zlib.crc32(bytes([b]), (~crc) & 0xFFFFFFFF)) & 0xFFFFFFFF

    def upd(self, c):
        self.k[0] = self.crc1(self.k[0], c)
        self.k[1] = ((self.k[1] + (self.k[0] & 255)) * 134775813 + 1) & 0xFFFFFFFF
        self.k[2] = self.crc1(self.k[2], self.k[1] >> 24)

    def dec(self, data):
        out = bytearray()
        for c in data:
            t = (self.k[2] | 2) & 0xFFFF
            p = c ^ (((t * (t ^ 1)) >> 8) & 255)
            self.upd(p)
            out.append(p)
        return bytes(out)


def parse_zip(data: bytes, password: bytes = None):
    eocd = data.rfind(b"PK\x05\x06")
    assert eocd >= 0, "无 EOCD"
    _, d0, d1, n1, n2, cdsize, cdoff, clen = struct.unpack("<IHHHHIIH", data[eocd:eocd + 22])
    assert n1 == n2 and eocd + 22 + clen == len(data), "EOCD 字段异常"
    comment = data[eocd + 22:eocd + 22 + clen]
    p = cdoff
    ents = []
    for _ in range(n2):
        (sig, vmade, vneed, flag, meth, tm, dtt, crc, cs, us, nl, el, cl, disk, iat, eat,
         off) = struct.unpack("<IHHHHHHIIIHHHHHII", data[p:p + 46])
        assert sig == 0x02014B50
        name = data[p + 46:p + 46 + nl]
        extra = data[p + 46 + nl:p + 46 + nl + el]
        ecom = data[p + 46 + nl + el:p + 46 + nl + el + cl]
        p += 46 + nl + el + cl
        (lsig, lneed, lflag, lmeth, ltm, ldt, lcrc, lcs, lus, lnl, lel) = struct.unpack(
            "<IHHHHHIIIHH", data[off:off + 30])
        assert lsig == 0x04034B50
        lname = data[off + 30:off + 30 + lnl]
        body = data[off + 30 + lnl + lel:off + 30 + lnl + lel + cs]
        same = (lflag, lmeth, ltm, ldt, lname) == (flag, meth, tm, dtt, name)
        if flag & 8:
            dd = data[off + 30 + lnl + lel + cs:off + 30 + lnl + lel + cs + 16]
            same = same and (lcrc, lcs, lus) == (0, 0, 0) and struct.unpack("<IIII", dd) == (0x08074B50, crc, cs, us)
        else:
            same = same and (lcrc, lcs, lus) == (crc, cs, us)
        plain = body
        check_ok = None
        if flag & 1:
            dec = IndepZipCrypto(password).dec(body)
            check_ok = dec[11] == ((tm >> 8) & 0xFF if flag & 8 else (crc >> 24) & 0xFF)
            plain = dec[12:]
        content = zlib.decompress(plain, -15) if meth == 8 else plain
        ents.append({"name": name, "flag": flag, "method": meth, "vmade": vmade, "crc_ok": zlib.crc32(content) &
                     0xFFFFFFFF == crc, "local_same": same, "content": content, "check_ok": check_ok,
                     "comment": ecom, "extra": extra, "size_ok": len(content) == us})
    assert p == cdoff + cdsize
    return ents, comment


def run(cmd, **kw):
    r = subprocess.run(cmd, capture_output=True, **kw)
    return r.returncode, r.stdout.decode("utf-8", "replace") + r.stderr.decode("utf-8", "replace")


def check_zip(rel, art, kw):
    print("[zip] " + rel)
    pwd = kw.get("password")
    ents, comment = parse_zip(art.data, pwd.encode() if pwd else None)
    check(all(e["local_same"] for e in ents), "本地头与中央目录一致")
    check(all(e["crc_ok"] and e["size_ok"] for e in ents), "独立解压后 CRC32 / 大小全部正确")
    check(TEST_MARKER.encode() in comment, "包注释含测试标记")
    if pwd:
        encd = [e for e in ents if e["flag"] & 1]
        check(len(encd) == 2 and all(e["check_ok"] for e in encd), "ZipCrypto：独立解密器校验字节正确（%d 个加密条目）" % len(encd))
        check(any(not e["flag"] & 1 for e in ents if not e["name"].endswith(b"/")), "存在未加密条目 README")
    if "GBK_FILENAME" in kw["features"]:
        check(all(not e["flag"] & 0x800 for e in ents), "GBK：所有条目 flag 无 0x800")
        check(all(e["vmade"] >> 8 == 0 for e in ents), "GBK：made-by 主机为 MS-DOS(0)")
        names = [e["name"] for e in ents]
        check(all(n.decode("cp936") for n in names) and any(max(n) > 0x7F for n in names),
              "GBK：名称字节可按 cp936 解码：%s" % [n.decode("cp936") for n in names])
        check(not any(_is_utf8_nonascii(n) for n in names), "GBK：名称字节不是 UTF-8")
        check(names[1] == "员工花名册/人事部_通讯录.txt".encode("cp936"), "GBK：名称字节与 cp936 编码逐字节相同")
        check(ents[2]["comment"] == "中文条目注释".encode("cp936"), "GBK：条目注释为 cp936")
    else:
        for e in ents:
            if max(e["name"], default=0) > 0x7F:
                check(e["flag"] & 0x800, "UTF-8 名 %s 设置 0x800" % e["name"].decode())
    # Python zipfile
    with zipfile.ZipFile(io.BytesIO(art.data)) as zf:
        if pwd:
            zf.setpassword(pwd.encode())
        check(zf.testzip() is None, "zipfile.testzip() 全部 CRC 通过")
        n = 0
        for zi in zf.infolist():
            if not zi.is_dir():
                zf.read(zi)
                n += 1
        check(n == len([e for e in ents if not e["name"].endswith(b"/")]), "zipfile 读出 %d 个文件条目" % n)
    p = OUT / rel
    if shutil.which("unzip"):
        cmd = ["unzip", "-t"] + (["-P", pwd] if pwd else []) + [str(p)]
        rc, out = run(cmd)
        check(rc == 0 and "No errors detected" in out, "unzip -t 通过")
        if "GBK_FILENAME" in kw["features"] and os.name == "nt":
            skip("unzip -O cp936：Windows 控制台不按 LC_ALL=C.UTF-8 输出，中文名由 windows_check 的 7-Zip 检查覆盖")
        elif "GBK_FILENAME" in kw["features"]:
            rc, out = run(["unzip", "-O", "cp936", "-l", str(p)], env=dict(os.environ, LC_ALL="C.UTF-8"))
            check("员工花名册/人事部_通讯录.txt" in out and "财务报表（内部）.csv" in out,
                  "unzip -O cp936 正确显示中文名")
            print("\n".join("      " + l for l in out.splitlines()[2:8]))


def _is_utf8_nonascii(b):
    if max(b) < 0x80:
        return False
    try:
        b.decode("utf-8")
        return True
    except UnicodeDecodeError:
        return False


def check_tar(rel, art, kw):
    print("[tar] " + rel)
    data = art.data
    raw = data
    if data[:2] == b"\x1f\x8b":
        mtime = struct.unpack("<I", data[4:8])[0]
        check(mtime == A.unix_time(st.DT), "gzip 头 MTIME = %d（dt 对应的时间戳）" % mtime)
        if rel.endswith(".tgz"):
            check(data[3] & 0x08 and data[10:10 + len(b"config_backup.tar\x00")] == b"config_backup.tar\x00",
                  "tgz 头 FNAME = config_backup.tar")
        else:
            check(not data[3] & 0x08, "tar.gz 头不写 FNAME")
        raw = gzip.decompress(data)
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as tf:
        ms = tf.getmembers()
        check(all(m.mtime == A.unix_time(st.DT) and m.uid == 0 and m.gid == 0 and m.uname == "" and m.gname == ""
                  for m in ms), "tar 成员 mtime/uid/gid/uname/gname 固定")
        check(all(not (set(m.pax_headers) - {"path"}) for m in ms), "PAX 头只含 path（无 atime/ctime/mtime 小数）")
        names = [m.name for m in ms]
        check("etc/app/说明.txt" in names, "中文名成员（PAX path）：%s" % names)
    p = OUT / rel
    if not _gnu_tar():
        skip("GNU tar -tvf：本机 tar 不是 GNU tar（Windows 的 tar.exe 是 bsdtar，由 windows_check 覆盖）")
        return
    rc, out = run(["tar", "-tvf", str(p)])
    check(rc == 0 and "说明.txt" in out, "GNU tar -tvf 通过")
    print("\n".join("      " + l for l in out.splitlines()[:4]))


def check_single(rel, art, kw):
    print("[single] " + rel)
    p = OUT / rel
    tool = "gzip" if rel.endswith(".gz") else ("bzip2" if rel.endswith(".bz2") else "xz")
    have = shutil.which(tool) is not None
    if rel.endswith(".gz"):
        d = art.data
        check(struct.unpack("<I", d[4:8])[0] == A.unix_time(st.DT), "gzip MTIME 固定")
        check(d[3] & 0x08 and d[10:].startswith(b"users_dump.sql\x00"), "gzip FNAME = users_dump.sql")
        plain = gzip.decompress(d)
        if have:
            rc, out = run(["gzip", "-dc", str(p)])
            rc2, out2 = run(["gzip", "-lvN", str(p)], env=dict(os.environ, TZ="Asia/Shanghai"))
            print("      " + out2.splitlines()[-1] if out2 else "")
    elif rel.endswith(".bz2"):
        plain = bz2.decompress(art.data)
        if have:
            rc, out = run(["bzip2", "-dc", str(p)])
    else:
        plain = lzma.decompress(art.data)
        if have:
            rc, out = run(["xz", "-dc", str(p)])
            rc3, out3 = run(["xz", "-lvv", str(p)])
            check("CRC64" in out3, "xz 校验类型 CRC64")
    if not have:
        skip("%s 命令行交叉验证：本机没有 %s（windows_check 用 7-Zip 测试）" % (tool, tool))
        return
    check(rc == 0 and out == plain.decode("utf-8"), "命令行解压结果与标准库一致")


def check_rar(rel, art, kw):
    print("[rar] " + rel)
    from ..extract import RarUnsupported, rar5_store_members
    check(art.data[:8] == A.RAR5_SIG, "RAR 5.0 签名")
    names = [n for n, _ in rar5_store_members(art.data)]
    check(names == ["运维交接/堡垒机账号.txt", "运维交接/redis.conf", "README.txt"],
          "独立读取器还原成员名与顺序（目录条目跳过）：%s" % names)
    bad = bytearray(art.data)
    bad[len(bad) // 2] ^= 0xFF
    try:
        rar5_store_members(bytes(bad))
        check(False, "改坏一个字节应报错")
    except RarUnsupported:
        check(False, "改坏一个字节应报结构错误，而不是\"不支持\"")
    except ValueError as ex:
        check(True, "改坏一个字节 → %s" % ex)
    from .windows_check import find_tool
    sz = find_tool("7z")
    if sz:
        rc, out = run([sz, "t", "-p", str(OUT / rel)])
        check(rc == 0 and "Everything is Ok" in out, "7-Zip 测试 RAR 5.0（存储方式）")
    else:
        skip("7-Zip 测试 RAR：本机没有 7-Zip")


def real_bsdtar_test():
    """Windows：假 bsdtar 是 POSIX 脚本，不能直接执行；改用系统自带 tar.exe 真实生成 7z，再用 7-Zip（若有）测试。"""
    print("[7z] Windows：用系统 tar.exe（bsdtar）真实生成 7z")
    ents = [A.entry("etc/"), A.entry("etc/readme.txt", "x " + TEST_MARKER), A.entry("b.txt", b"")]
    try:
        a = A.seven_zip(ents, dt=st.DT)
    except A.ToolUnavailable as ex:
        skip("没有可用的 bsdtar：%s" % str(ex)[:120])
        return
    check(a.data[:6] == A.SEVENZ_SIG, "seven_zip（系统 tar.exe）返回 7z 签名数据")
    check(A.seven_zip(ents, dt=st.DT).data == a.data, "同输入两次调用结果一致（同一台机器、同一 bsdtar）")
    from .windows_check import find_tool
    sz = find_tool("7z")
    if not sz:
        skip("7-Zip 测试：本机没有 7-Zip")
        return
    p = OUT / "real_bsdtar.7z"
    p.write_bytes(a.data)
    rc, out = run([sz, "t", "-p", str(p)])
    check(rc == 0 and "Everything is Ok" in out, "7-Zip 测试系统 tar.exe 生成的 7z")


def fake_bsdtar_test():
    if os.name == "nt":
        real_bsdtar_test()
        return
    print("[7z] 假 bsdtar 管道测试")
    fd = OUT / "fake_bin"
    fd.mkdir(parents=True, exist_ok=True)
    log = OUT / "fake_bsdtar.log"
    script = fd / "bsdtar"
    script.write_text('''#!/usr/bin/env python3
import json, os, sys, tarfile
log = os.environ["FAKE_BSDTAR_LOG"]
a = sys.argv[1:]
with open(log, "a", encoding="utf-8") as f:
    f.write(json.dumps({"argv": a, "cwd": os.getcwd()}) + "\\n")
if a == ["--version"]:
    print("bsdtar 3.5.2 - libarchive 3.5.2 zlib/1.2.5.f-ipp bz2lib/1.0.6"); sys.exit(0)
if a[:2] == ["-tf", "out.7z"]:
    d = open("out.7z", "rb").read()
    for n in json.loads(d[10:].decode()):
        print(n)
    sys.exit(0)
i = a.index("-cf")
assert a[:2] == ["--format", "7zip"], a
assert a[i + 1] == "out.7z" and a[i + 2].startswith("@") and len(a) == i + 3, a
src = a[i + 2][1:]
assert not os.path.isabs(src)
with tarfile.open(src) as tf:
    ms = tf.getmembers()
    info = [{"name": m.name + ("/" if m.isdir() else ""), "mtime": m.mtime, "uid": m.uid, "gid": m.gid,
             "pax": sorted(m.pax_headers)} for m in ms]
with open(log, "a", encoding="utf-8") as f:
    f.write(json.dumps({"members": info}, ensure_ascii=False) + "\\n")
open("out.7z", "wb").write(b"7z\\xbc\\xaf\\x27\\x1c\\x00\\x04FK" + json.dumps([x["name"] for x in info]).encode())
''', encoding="utf-8")
    script.chmod(0o755)
    if log.exists():
        log.unlink()
    os.environ["FAKE_BSDTAR_LOG"] = str(log)
    a = A.seven_zip([
        A.entry("etc/"), A.entry("etc/说明.txt", "x " + TEST_MARKER), A.entry("b.txt", b"")],
        dt=st.DT, compression="lzma2", level=9, tar_exe=str(script))
    check(a.data[:6] == A.SEVENZ_SIG, "seven_zip 返回 7z 签名数据")
    recs = [json.loads(l) for l in log.read_text(encoding="utf-8").splitlines()]
    cmds = [r["argv"] for r in recs if "argv" in r]
    print("      命令：" + " | ".join(" ".join(c) for c in cmds))
    check(cmds[0] == ["--version"], "先执行 --version 探测")
    check(cmds[1] == ["--format", "7zip", "-cf", "out.7z", "@in.tar"], "再实际打包探测 7z")
    check(cmds[2] == ["--format", "7zip", "--options", "7zip:compression=lzma2,7zip:compression-level=9", "-cf",
                      "out.7z", "@in.tar"], "正式打包命令行")
    check(cmds[3] == ["-tf", "out.7z"], "-tf 列表核对")
    check(len({r["cwd"] for r in recs if "argv" in r and r["argv"] != ["--version"]}) == 2, "每次在独立临时目录中运行")
    mem = [r["members"] for r in recs if "members" in r][-1]
    check([m["name"] for m in mem] == ["etc/", "etc/说明.txt", "b.txt"], "中间 tar 条目名与顺序")
    check(all(m["mtime"] == A.unix_time(st.DT) and m["uid"] == 0 and m["gid"] == 0 for m in mem),
          "中间 tar mtime/uid/gid 固定")
    check(all(set(m["pax"]) <= {"path"} for m in mem), "中间 tar 不含 atime/ctime")
    b = A.seven_zip([A.entry("etc/"), A.entry("etc/说明.txt", "x " + TEST_MARKER), A.entry("b.txt", b"")],
                    dt=st.DT, compression="lzma2", level=9, tar_exe=str(script))
    check(a.data == b.data, "同输入两次调用结果一致（取决于 bsdtar，这里为假工具）")
    # GNU tar 应判为不可用
    A._PROBE_CACHE.clear()
    try:
        A.find_bsdtar("/usr/bin/tar")
        check(False, "GNU tar 应被判为不可用")
    except A.ToolUnavailable as ex:
        check("不是 bsdtar" in str(ex), "GNU tar → ToolUnavailable：%s" % str(ex)[:80])
    try:
        A.find_bsdtar("/nonexistent/tar.exe")
        check(False, "不存在的路径应抛 ToolUnavailable")
    except A.ToolUnavailable:
        check(True, "不存在的路径 → ToolUnavailable")
    # PATH 查找：把假 bsdtar 放到 PATH 前面
    old = os.environ["PATH"]
    os.environ["PATH"] = str(fd) + os.pathsep + old
    try:
        check(A.find_bsdtar() == shutil.which("bsdtar"), "PATH 中的 bsdtar 被找到")
    finally:
        os.environ["PATH"] = old
        A._PROBE_CACHE.clear()


# ---------------------------------------------------------------------------
# kdbx
# ---------------------------------------------------------------------------

def ossl(args, data):
    r = subprocess.run(["openssl"] + args, input=data, capture_output=True)
    if r.returncode != 0:
        raise RuntimeError(r.stderr.decode())
    return r.stdout


def kdbx_checks():
    print("[kdbx]")
    s = K.Salsa20(b"\x80" + b"\x00" * 31, b"\x00" * 8)
    check(s.keystream(64).hex().upper() ==
          "E3BE8FDD8BECA2E3EA8EF9475B29A6E7003951E1097A5C38D23B7A5FAD9F6844"
          "B22C97559E2723C7CBBD3FE4FC8D9A0744652A83E72A9C461876AF4D7EF1A117",
          "Salsa20 ECRYPT Set1 向量0（256 位密钥）")
    s1 = stk.build(random.Random(42))
    s2 = stk.build(random.Random(42))
    (rel, (art, kw)), = s1.items()
    check(art.data == s2[rel][0].data, "确定性：%s 两次一致" % rel)
    art.save(OUT / rel)
    r = K.read_kdbx(art.data, stk.MASTER)
    check(r["version"] == "3.1", "版本 3.1")
    got = {(e["Title"], e["UserName"], e["Password"]) for e in r["entries"]}
    exp = {(e["title"], e["username"], e["password"]) for e in stk.ENTRIES}
    check(got == exp, "read_kdbx 还原全部条目与明文口令")
    pe = [e for e in r["entries"] if e["Title"] == "生产数据库"][0]
    check(pe["恢复码"] == "RC-7788-9911" and pe["group"] == "运维/数据库", "自定义受保护字段与组路径")
    for p in kw["planted"]:
        check(p["value"] in r["texts"], "埋设值 %s 可由解密文本得到" % p["value"])
    check(any(TEST_MARKER in t for t in r["texts"]), "解密后含测试标记")
    try:
        K.read_kdbx(art.data, "wrong-password")
        check(False, "错误口令应失败")
    except ValueError:
        check(True, "错误口令被拒绝")
    hdr = art.data[:12]
    check(struct.unpack("<III", hdr) == (0x9AA2D903, 0xB54BFB67, 0x00030001), "签名与版本字节")
    if shutil.which("file"):
        print("      file: " + subprocess.run(["file", "-b", str(OUT / rel)], capture_output=True,
                                                 text=True).stdout.strip())

    # ---- openssl 独立解开（rounds=3 以便逐轮调用 openssl）
    if not shutil.which("openssl"):
        print("  跳过 openssl 交叉验证")
        return
    a = K.kdbx(password="Ossl#Check1", rng=random.Random(9), rounds=3,
               entries=[{"title": "测试", "username": "u1", "password": "P@ss-中文-1"},
                        {"title": "二", "username": "u2", "password": "Second#2", "group": "G"}])
    d = a.data
    pos, hdrs = 12, {}
    while True:
        fid, size = d[pos], struct.unpack("<H", d[pos + 1:pos + 3])[0]
        hdrs[fid] = d[pos + 3:pos + 3 + size]
        pos += 3 + size
        if fid == 0:
            break
    check(sorted(hdrs) == [0, 2, 3, 4, 5, 6, 7, 8, 9, 10], "头字段 id 集合")
    check([len(hdrs[i]) for i in (2, 3, 4, 5, 6, 7, 8, 9, 10)] == [16, 4, 32, 32, 8, 16, 32, 32, 4], "头字段长度")
    check(struct.unpack("<Q", hdrs[6])[0] == 3 and struct.unpack("<I", hdrs[10])[0] == 2 and
          struct.unpack("<I", hdrs[3])[0] == 1, "rounds=3、InnerRandomStreamID=2、gzip")
    comp = hashlib.sha256(hashlib.sha256("Ossl#Check1".encode()).digest()).digest()
    t = comp
    for _ in range(3):
        t = ossl(["enc", "-aes-256-ecb", "-nopad", "-nosalt", "-K", hdrs[5].hex()], t)
    key = hashlib.sha256(hdrs[4] + hashlib.sha256(t).digest()).digest()
    plain = ossl(["enc", "-d", "-aes-256-cbc", "-K", key.hex(), "-iv", hdrs[7].hex()], d[pos:])
    check(plain[:32] == hdrs[9], "openssl AES-256-CBC 解密后 StreamStartBytes 一致")
    p = 32
    idx, bs = struct.unpack("<I", plain[p:p + 4])[0], struct.unpack("<I", plain[p + 36:p + 40])[0]
    blk = plain[p + 40:p + 40 + bs]
    check(idx == 0 and hashlib.sha256(blk).digest() == plain[p + 4:p + 36], "HashedBlockStream 块 0 哈希")
    tail = plain[p + 40 + bs:]
    check(tail == struct.pack("<I", 1) + b"\x00" * 32 + b"\x00\x00\x00\x00", "结束块")
    xml = subprocess.run(["gzip", "-dc"], input=blk, capture_output=True).stdout
    root = ET.fromstring(xml)
    check(base64.b64decode(root.findtext("Meta/HeaderHash")) == hashlib.sha256(d[:pos]).digest(), "HeaderHash")
    sal = K.Salsa20(hashlib.sha256(hdrs[8]).digest(), bytes.fromhex("E830094B97205D2A"))
    vals = [sal.process(base64.b64decode(v.text or "")).decode() for v in root.iter("Value")
            if v.get("Protected") == "True"]
    check(vals == ["P@ss-中文-1", "Second#2"], "openssl 路径解出受保护口令 %s" % vals)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    s1 = st.build(random.Random(42))
    s2 = st.build(random.Random(42))
    for rel in s1:
        check(s1[rel][0].data == s2[rel][0].data, "确定性：%s 两次生成一致" % rel)
    for rel, (art, kw) in s1.items():
        art.save(OUT / rel)
    for rel, (art, kw) in s1.items():
        fmt = kw["format"]
        if fmt == "zip":
            check_zip(rel, art, kw)
        elif fmt in ("tar", "tar.gz", "tgz"):
            check_tar(rel, art, kw)
        elif fmt in ("gz", "bz2", "xz"):
            check_single(rel, art, kw)
        elif fmt == "rar":
            check_rar(rel, art, kw)
        texts = A.extract_texts(art.data, password=kw.get("password"), name=rel)
        allt = "\n".join(texts)
        for p in kw["planted"]:
            check(p["value"] in allt, "%s：extract_texts 递归得到埋设值 %s" % (rel, p["value"]))
            check(any(p["value"] in t for t in art.texts), "%s：Artifact.texts 含埋设值 %s" % (rel, p["value"]))
        check(TEST_MARKER in allt, "%s：解开后含测试标记" % rel)
    # 额外：bit3 数据描述符 + ZipCrypto、unix made-by、Unicode Path 扩展域
    z = A.zip_archive([("a/中文.txt", "hello " * 50), ("b.bin", bytes(range(256)))], password="pw123",
                      rng=random.Random(3), data_descriptor=True, made_by="unix")
    ents, _ = parse_zip(z.data, b"pw123")
    check(all(e["flag"] & 0x9 == 0x9 and e["check_ok"] and e["crc_ok"] and e["local_same"] for e in ents),
          "bit3 数据描述符 + ZipCrypto（校验字节=时间高字节）")
    with zipfile.ZipFile(io.BytesIO(z.data)) as zf:
        check(zf.read("a/中文.txt", pwd=b"pw123") == ("hello " * 50).encode(), "zipfile 解密 bit3 条目")
        check(zf.getinfo("b.bin").external_attr >> 16 == 0o100644, "unix made-by 外部属性")
    (OUT / "extra_dd.zip").write_bytes(z.data)
    if shutil.which("unzip"):
        rc, out = run(["unzip", "-P", "pw123", "-t", str(OUT / "extra_dd.zip")])
        check(rc == 0, "unzip -t bit3 加密包")
    else:
        skip("unzip -t bit3 加密包：本机没有 unzip")
    g = A.gbk_zip([("报告.txt", "x")], unicode_extra=True)
    ents, _ = parse_zip(g.data)
    ex = ents[0]["extra"]
    check(ex[:2] == b"\x75\x70" and ex[9:].decode() == "报告.txt", "Info-ZIP Unicode Path 扩展域 0x7075")
    if sys.version_info >= (3, 12):  # zipfile 从 3.12 起读取 0x7075
        with zipfile.ZipFile(io.BytesIO(g.data)) as zf:
            check(zf.namelist() == ["报告.txt"], "zipfile 识别 0x7075 扩展域中的 UTF-8 名")
    check([n for n, _ in A.iter_members(g.data)] == ["报告.txt"], "iter_members 还原中文名")
    fake_bsdtar_test()
    kdbx_checks()
    print("\n结果：%s（%d 项失败）" % ("全部通过" if not FAIL else "有失败", len(FAIL)))
    sys.exit(1 if FAIL else 0)


if __name__ == "__main__":
    main()
