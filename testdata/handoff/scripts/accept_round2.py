"""accept_round2.py：第二轮修复 + 新实体类型补充（合并成一次交付的 testdata-entity-result.zip）的验收。

也能验只含第二轮修复的交付物：没有新增文件时，新增相关的检查自然为空；--profile 不达标仍记为问题（补充任务要求达标）。

我方复验用，也可以交给对方自查：机器能判的全部跑完，判不了的整理成复核材料。只用 Python 标准库与包里的 fmtkit。

用法（两种布局都行）：

  本仓库布局（脚本在 testdata/handoff/scripts/ 下，默认用同目录上一级的 testdata-round2-bundle.zip 当基线）：
    python -I testdata/handoff/scripts/accept_round2.py <交付 zip 或已解开的目录> --out <新的空目录>
  交接包布局（脚本在解开的包根目录的 scripts/ 下，默认用这个包根目录当基线）：
    python -I scripts/accept_round2.py <交付 zip 或已解开的目录> --out <新的空目录>

  选项：
    --bundle <zip 或目录>     基线（testdata-round2-bundle.zip 或它解开后的目录）
    --industries a,b,…       只验这些行业（默认 12 个全验；跨行业扫描只在全验时跑）
    --jobs N                 并行生成的行业数（默认 4）
    --skip-windows-check     不跑 windows_check（它逐个行业串行，最慢）
    --skip-xindustry         不跑跨行业扫描

做什么（结果写进 <out>/summary.md 与 summary.json，各步骤的原始输出在 <out>/logs/）：
  0. 工作区：在 <out>/ws 里放基线（工具包、未改的生成脚本、reference/corpus、round2 清单、上一轮报告），再叠上交付物。
     交付物只接受 testdata/generators/ 与 testdata/reports/ 下的普通文件：绝对路径、盘符、..、符号链接、超大条目一律拒绝，
     其余路径（如 testdata/tools/、testdata/corpus/）不解出、记为问题。testdata/generators/_lib/ 必须与基线逐字节相同（6.10）。
  1. 生成两次（PYTHONHASHSEED=1、=2），逐文件 sha256 比较（确定性）。
  2. fmtkit.validate --strict、winpath_check、windows_check（可跳过）、coverage（全语料 --markdown；各行业 --profile 必须达标，
     这是新实体类型补充的验收条件）；生成输出里要有"数量与篇幅下限：全部满足"（行业脚本自带的下限自检）。
  3. 改动范围：与 reference/corpus 逐文件、逐 manifest 条目比较；scripts/corpus_diff.py 的 --allow 只给本行业 round2 清单 file 字段里的
     文件，清单之外的变化记为"未声明的变化"，要在对方报告的偏离说明里找到理由（人工核对）。必修条目（test_impact=必修）的文件一个都没变算问题；
     删除文件、条目、埋设值或特征一律算问题（6.2）。新增文件（补充任务的加法）允许，但文件与 manifest 条目必须一一对应。
  4. scripts/residue_scan.py：只作参考（默认值残留都是可选项），有命中记为说明，不算问题。
  5. known_hosts：每一条 |1| 哈希条目都要作为 host 埋设，note 写"明文为 <主机>"，并且 HMAC-SHA1 对得上（validate 不查这一项）。
  6. 证书登记表（只作参考）：文本文件里同一行写着证书文件路径与"到期 / 有效期至 / 表格里的日期"的，与该文件叶证书的 notAfter（+08:00）
     比较年月或日期，对不上记为说明。证书从 PEM / DER / p12 / pfx / JKS 里取，p12 / pfx 用 manifest 登记的口令解开。
  7. 报告格式：testdata/reports/entity/<行业>.md 与 entity/summary.md 要有（补充任务的报告，内容人工看）；
     testdata/reports/<行业>.md 只在上一轮报告末尾追加两节（前面的内容逐字不变）；"## 第二轮修复记录"里每条必修 id 都有一行
     并写"已修"（可选条目修了的可以列，没修的不用写）；有"## 第二轮验收结果"；testdata/reports/fix-round2-summary.md 存在。
  8. 跨行业扫描：scripts/xindustry.py 分别扫 reference/corpus 与新语料，列出新增的相同句子组与新增的 ≥ 0.65 相似场景对。
  9. 复核材料：<out>/review/<行业>.md 逐条列出 finding、对方报告里对应的那一行、改动过的生成脚本、该条文件的变化与自动检查结果，
     供人工或子 agent 复核判断"修得对不对"（例如日志与表格的数字关系、姓名与性别是否相称）。

退出码：0 = 机器能判的项目全部通过；1 = 有不通过的项目（见 summary.md）；2 = 参数、环境或工作区问题。
交付物里的生成脚本是外来代码，本脚本会在 <out>/ws 里运行它们（与对方的做法相同）；验收前请先确认交付物来源。
"""
from __future__ import annotations

import argparse
import base64
import collections
import concurrent.futures as cf
import datetime as _dt
import hashlib
import hmac
import json
import os
import pathlib
import re
import shutil
import stat
import subprocess
import sys
import time
import zipfile

sys.dont_write_bytecode = True
try:
    sys.stdout.reconfigure(encoding="utf-8")
except Exception:  # noqa: BLE001
    pass

ALL = ["finance-bank", "energy", "insurance", "securities", "government", "manufacturing", "internet", "media",
       "civil-aviation", "education", "healthcare", "telecom"]
DELIVERY_PREFIXES = ("testdata/generators/", "testdata/reports/")
MAX_MEMBER = 64 * 2**20
MAX_TOTAL = 512 * 2**20
MAX_MEMBERS = 20000
TZ8 = _dt.timezone(_dt.timedelta(hours=8))
UTC = _dt.timezone.utc
HERE = pathlib.Path(__file__).resolve().parent


class Fatal(Exception):
    pass


# ======================================================================================== 工作区
def _clean_name(name: str):
    """zip 条目名 → 安全的相对路径（posix）；不安全的返回 None。"""
    n = name.replace("\\", "/")
    if not n or n.startswith("/") or re.match(r"^[A-Za-z]:", n) or "\x00" in n:
        return None
    parts = [p for p in n.split("/") if p not in ("", ".")]
    if not parts or any(p == ".." for p in parts):
        return None
    return "/".join(parts)


def safe_unpack(zpath: pathlib.Path, dest: pathlib.Path, prefixes=None):
    """解开 zip：返回 (解出的相对路径列表, 拒绝的条目 [(名字, 原因)])。prefixes 给出时只接受这些前缀下的文件。"""
    took, rejected = [], []
    total = 0
    with zipfile.ZipFile(zpath) as z:
        infos = z.infolist()
        if len(infos) > MAX_MEMBERS:
            raise Fatal("%s 条目数 %d 超过上限 %d" % (zpath, len(infos), MAX_MEMBERS))
        for zi in infos:
            if zi.is_dir():
                continue
            rel = _clean_name(zi.filename)
            mode = (zi.external_attr >> 16) & 0xFFFF
            if rel is None:
                rejected.append((zi.filename, "路径不安全（绝对路径、盘符或 ..）"))
                continue
            if stat.S_ISLNK(mode):
                rejected.append((zi.filename, "符号链接"))
                continue
            if prefixes and not rel.startswith(prefixes):
                rejected.append((zi.filename, "不在允许的目录下（只接受 %s）" % "、".join(prefixes)))
                continue
            if zi.file_size > MAX_MEMBER:
                rejected.append((zi.filename, "条目过大（%d 字节）" % zi.file_size))
                continue
            total += zi.file_size
            if total > MAX_TOTAL:
                raise Fatal("%s 解开后超过 %d MB" % (zpath, MAX_TOTAL // 2**20))
            target = (dest / rel).resolve()
            if dest.resolve() not in target.parents:
                rejected.append((zi.filename, "解出位置越界"))
                continue
            target.parent.mkdir(parents=True, exist_ok=True)
            with z.open(zi) as src, open(target, "wb") as out:
                left = MAX_MEMBER + 1
                while True:
                    buf = src.read(1 << 20)
                    if not buf:
                        break
                    left -= len(buf)
                    if left <= 0:
                        raise Fatal("%s 实际大小超过声明" % zi.filename)
                    out.write(buf)
            took.append(rel)
    return took, rejected


def _copy_tree(src: pathlib.Path, dst: pathlib.Path):
    if src.is_dir():
        shutil.copytree(src, dst, dirs_exist_ok=True, symlinks=False,
                        ignore=shutil.ignore_patterns("__pycache__", ".fmtkit-cache", "*.pyc"))


def find_default_bundle():
    zp = HERE.parent / "testdata-round2-bundle.zip"
    if zp.is_file():
        return zp
    if (HERE.parent / "reference" / "corpus").is_dir() and (HERE.parent / "round2" / "findings").is_dir():
        return HERE.parent
    return None


BUNDLE_PARTS = ("scripts", "testdata/tools", "testdata/generators", "testdata/README.md", "testdata/reports",
                "reference/corpus", "round2/findings", "review/findings")


def prepare(bundle: pathlib.Path, delivery: pathlib.Path, ws: pathlib.Path):
    info = {"bundle": str(bundle), "delivery": str(delivery), "rejected": [], "delivered": []}
    if bundle.is_file():
        _took, rej = safe_unpack(bundle, ws)
        if rej:
            raise Fatal("基线压缩包里有不安全的条目：%s" % rej[:3])
    elif bundle.is_dir():
        for part in BUNDLE_PARTS:
            s = bundle / part
            if s.is_file():
                (ws / part).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(s, ws / part)
            else:
                _copy_tree(s, ws / part)
    else:
        raise Fatal("找不到基线：%s" % bundle)
    for need in ("testdata/tools/fmtkit/__init__.py", "reference/corpus", "round2/findings", "scripts/residue_scan.py",
                 "scripts/corpus_diff.py"):
        if not (ws / need).exists():
            raise Fatal("基线里缺少 %s" % need)
    shutil.rmtree(ws / "testdata" / "corpus", ignore_errors=True)
    _copy_tree(ws / "testdata" / "generators", ws / "_baseline" / "generators")
    _copy_tree(ws / "testdata" / "reports", ws / "_baseline" / "reports")
    if delivery.is_file():
        took, rej = safe_unpack(delivery, ws, DELIVERY_PREFIXES)
        info["delivered"], info["rejected"] = took, rej
    elif delivery.is_dir():
        for pre in DELIVERY_PREFIXES:
            src = delivery / pre
            if src.is_dir():
                for p in sorted(src.rglob("*")):
                    if p.is_symlink():
                        info["rejected"].append((p.relative_to(delivery).as_posix(), "符号链接"))
                    elif p.is_file() and "__pycache__" not in p.parts:
                        rel = p.relative_to(delivery).as_posix()
                        (ws / rel).parent.mkdir(parents=True, exist_ok=True)
                        shutil.copy2(p, ws / rel)
                        info["delivered"].append(rel)
        for p in sorted(delivery.rglob("*")):
            rel = p.relative_to(delivery).as_posix()
            if p.is_file() and not rel.startswith(DELIVERY_PREFIXES):
                info["rejected"].append((rel, "不在允许的目录下（只接受 %s）" % "、".join(DELIVERY_PREFIXES)))
    else:
        raise Fatal("找不到交付物：%s" % delivery)
    for p in (ws / "testdata" / "generators").rglob("__pycache__"):
        shutil.rmtree(p, ignore_errors=True)
    return info


def tree_digest(root: pathlib.Path):
    out = {}
    if root.is_dir():
        for p in sorted(root.rglob("*")):
            if p.is_file() and "__pycache__" not in p.parts and p.suffix != ".pyc":
                out[p.relative_to(root).as_posix()] = hashlib.sha256(p.read_bytes()).hexdigest()
    return out


def generator_changes(ws: pathlib.Path):
    a, b = tree_digest(ws / "_baseline" / "generators"), tree_digest(ws / "testdata" / "generators")
    changed = sorted(k for k in a.keys() & b.keys() if a[k] != b[k])
    added, removed = sorted(b.keys() - a.keys()), sorted(a.keys() - b.keys())
    lib = [k for k in changed + added + removed if k.startswith("_lib/")]
    return {"changed": changed, "added": added, "removed": removed, "lib": lib}


# ======================================================================================== 运行
def run(cmd, cwd, log: pathlib.Path, seed=None, timeout=3600):
    env = dict(os.environ, PYTHONIOENCODING="utf-8", PYTHONDONTWRITEBYTECODE="1")
    if seed is not None:
        env["PYTHONHASHSEED"] = str(seed)
    t0 = time.time()
    try:
        r = subprocess.run(cmd, cwd=str(cwd), capture_output=True, timeout=timeout, env=env, stdin=subprocess.DEVNULL)
        out, rc = r.stdout.decode("utf-8", "replace") + r.stderr.decode("utf-8", "replace"), r.returncode
    except subprocess.TimeoutExpired:
        out, rc = "超时（%d 秒）" % timeout, -9
    log.write_text(out, encoding="utf-8")
    return rc, out, round(time.time() - t0)


def tail(text, n=6):
    return [ln for ln in text.splitlines() if ln.strip()][-n:]


def listing(root: pathlib.Path):
    return {p.relative_to(root).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(root.rglob("*")) if p.is_file()}


def gen_and_check(ws: pathlib.Path, out: pathlib.Path, ind: str):
    py, tools, logs = sys.executable, ws / "testdata" / "tools", out / "logs"
    corpus = ws / "testdata" / "corpus" / ind
    gen = [py, str(ws / "testdata" / "generators" / (ind + ".py"))]
    res = {"industry": ind}
    rc1, o1, t1 = run(gen, tools, logs / (ind + ".gen1.log"), seed=1)
    l1 = listing(corpus) if corpus.is_dir() else {}
    rc2, o2, t2 = run(gen, tools, logs / (ind + ".gen2.log"), seed=2)
    l2 = listing(corpus) if corpus.is_dir() else {}
    diff = sorted(k for k in l1.keys() | l2.keys() if l1.get(k) != l2.get(k))
    res["gen"] = {"rc": [rc1, rc2], "sec": [t1, t2], "files": len(l2), "tail": tail(o2, 3),
                  "quota_ok": "数量与篇幅下限：全部满足" in o2}
    res["determinism"] = {"ok": rc1 == 0 and rc2 == 0 and not diff and bool(l2), "differ": diff[:20], "n_differ": len(diff)}
    if rc2 != 0:
        return res
    rc, o, t = run([py, "-m", "fmtkit.validate", str(corpus), "--strict"], tools, logs / (ind + ".validate.log"))
    res["validate"] = {"rc": rc, "sec": t, "tail": tail(o, 4)}
    rc, o, _ = run([py, "-m", "fmtkit._selftest.winpath_check", str(corpus)], tools, logs / (ind + ".winpath.log"))
    res["winpath"] = {"rc": rc, "tail": tail(o, 2)}
    rc, o, _ = run([py, "-m", "fmtkit.coverage", str(corpus), "--profile"], tools, logs / (ind + ".profile.log"))
    res["profile"] = {"rc": rc, "tail": tail(o, 2)}
    return res


# ======================================================================================== 改动范围
def finding_files(f):
    return [p.strip() for p in re.split(r"[；;]\s*", f.get("file", "")) if p.strip()]


def corpus_changes(ref: pathlib.Path, new: pathlib.Path):
    """逐文件 sha256 与逐 manifest 条目比较，返回 {路径: [变化说明, …]}。"""
    a, b = listing(ref), listing(new)
    ch = collections.defaultdict(list)
    for p in sorted(a.keys() | b.keys()):
        if p == "manifest.json":
            continue
        if p not in b:
            ch[p].append("文件被删除")
        elif p not in a:
            ch[p].append("新增文件")
        elif a[p] != b[p]:
            ch[p].append("字节变了")
    try:
        ma = {e["path"]: e for e in json.loads((ref / "manifest.json").read_text(encoding="utf-8-sig"))["files"]}
        mb = {e["path"]: e for e in json.loads((new / "manifest.json").read_text(encoding="utf-8-sig"))["files"]}
    except (OSError, ValueError, KeyError):
        ch["manifest.json"].append("读不出 manifest")
        return dict(ch)
    for p in sorted(ma.keys() | mb.keys()):
        ea, eb = ma.get(p), mb.get(p)
        if ea is None:
            ch[p].append("manifest 新增条目")
        elif eb is None:
            ch[p].append("manifest 条目被删除")
        else:
            for k in sorted(set(ea) | set(eb)):
                if json.dumps(ea.get(k), ensure_ascii=False, sort_keys=True) != json.dumps(eb.get(k), ensure_ascii=False, sort_keys=True):
                    ch[p].append("manifest 的 %s 变了" % k)
            na, nb = len(ea.get("planted") or []), len(eb.get("planted") or [])
            if nb < na:
                ch[p].append("planted 由 %d 条减为 %d 条" % (na, nb))
            for k in ("features", "risks"):
                gone = sorted(set(ea.get(k) or []) - set(eb.get(k) or []))
                if gone:
                    ch[p].append("%s 去掉 %s" % (k, "、".join(gone)))
    return dict(ch)


# 6.2"修复不是删除"：这些变化即使落在清单文件上也算问题；去掉风险标签可能是 finding 要求的（如 government-r2-11 复核 plaintext_credential），记为说明。
_DELETION = ("文件被删除", "manifest 条目被删除", "planted 由", "features 去掉")


def check_single_charset(corpus: pathlib.Path, rel: str):
    """eml 的每个 Content-Type 头里 charset 最多出现一次（工具包 A3 修的问题）。"""
    p = corpus / rel
    if not p.is_file():
        return ["%s 不存在" % rel]
    u = re.sub(r"\r?\n[ \t]+", " ", p.read_bytes().decode("utf-8", "replace"))
    return ["%s 的 Content-Type 里 charset 出现多次：%s" % (rel, ln[:80]) for ln in u.splitlines()
            if ln.lower().startswith("content-type:") and ln.lower().count("charset=") > 1]


# 只靠新工具包就修好的条目：reference/corpus 本来就是新工具包生成的，文件不变是正常的，改为直接检查问题是否还在。
TOOLKIT_ONLY = {"energy-r2-02": check_single_charset, "insurance-r2-03": check_single_charset}


# ======================================================================================== known_hosts
_KH_NOTE = re.compile(r"明文为\s*(\S+)")


def check_known_hosts(corpus: pathlib.Path, manifest: dict):
    probs, checked = [], 0
    for e in manifest.get("files", []):
        if e.get("format") != "known_hosts" and not e["path"].endswith("known_hosts"):
            continue
        p = corpus / e["path"]
        if not p.is_file():
            continue
        planted = {}
        for x in e.get("planted") or []:
            if isinstance(x, dict) and str(x.get("value", "")).startswith("|1|"):
                planted[x["value"]] = x
        nth = 0
        for no, line in enumerate(p.read_bytes().decode("utf-8", "replace").splitlines(), 1):
            s = line.strip()
            if not s or s.startswith("#"):
                continue
            host = s.split()[0]
            if not host.startswith("|1|"):
                continue
            checked += 1
            nth += 1
            at = "%s 第 %d 条哈希条目（文件第 %d 行）" % (e["path"], nth, no)
            x = planted.get(host)
            if x is None:
                probs.append(at + "没有作为埋设值登记")
                continue
            if x.get("type") != "host":
                probs.append(at + "登记的类型是 %s，应为 host" % x.get("type"))
            m = _KH_NOTE.search(str(x.get("note") or ""))
            if not m:
                probs.append(at + "的 note 没有写“明文为 <主机>”")
                continue
            try:
                _, _, salt, digest = host.split("|")
                ok = hmac.new(base64.b64decode(salt), m.group(1).encode("utf-8"), hashlib.sha1).digest() == base64.b64decode(digest)
            except (ValueError, TypeError):
                ok = False
            if not ok:
                probs.append(at + "：note 写的明文 %s 与哈希对不上" % m.group(1))
    return probs, checked


# ======================================================================================== 证书
def _tlv(b, i):
    tag = b[i]
    ln = b[i + 1]
    if ln < 0x80:
        return tag, i + 2, ln
    n = ln & 0x7F
    if n == 0 or n > 4:
        raise ValueError("长度")
    return tag, i + 2 + n, int.from_bytes(b[i + 2:i + 2 + n], "big")


def _time(b, i):
    tag, p, ln = _tlv(b, i)
    s = b[p:p + ln].decode("ascii")
    if tag == 0x17:
        yy = int(s[:2])
        t = _dt.datetime((2000 if yy < 50 else 1900) + yy, int(s[2:4]), int(s[4:6]), int(s[6:8]), int(s[8:10]), int(s[10:12]))
    elif tag == 0x18:
        t = _dt.datetime(int(s[:4]), int(s[4:6]), int(s[6:8]), int(s[8:10]), int(s[10:12]), int(s[12:14]))
    else:
        raise ValueError("时间")
    return t.replace(tzinfo=UTC), p + ln


def _cn(b, start, end):
    i = b.find(b"\x06\x03\x55\x04\x03", start, end)
    if i < 0:
        return ""
    tag, p, ln = _tlv(b, i + 5)
    return b[p:p + ln].decode("utf-8", "replace")


def parse_cert(b, i):
    """在 b[i] 处解析一张 X.509 证书，返回 (证书信息, 结束位置)；不是证书时抛异常。"""
    tag, p, ln = _tlv(b, i)
    if tag != 0x30:
        raise ValueError("不是 SEQUENCE")
    end = p + ln
    if end > len(b):
        raise ValueError("越界")
    tag, q, ln2 = _tlv(b, p)
    if tag != 0x30:
        raise ValueError("TBS")
    tbs_end = q + ln2
    tag, r, ln3 = _tlv(b, q)
    if tag == 0xA0:
        r += ln3
        tag, r2, ln4 = _tlv(b, r)
    else:
        r2, ln4 = r, ln3
    if tag != 0x02:
        raise ValueError("序列号")
    r = r2 + ln4
    tag, r2, ln4 = _tlv(b, r)                    # signature AlgorithmIdentifier
    r = r2 + ln4
    tag, r2, ln4 = _tlv(b, r)                    # issuer
    issuer = _cn(b, r2, r2 + ln4)
    r = r2 + ln4
    tag, r2, ln4 = _tlv(b, r)                    # validity
    if tag != 0x30:
        raise ValueError("validity")
    nb, k = _time(b, r2)
    na, _k = _time(b, k)
    r = r2 + ln4
    tag, r2, ln4 = _tlv(b, r)                    # subject
    subject = _cn(b, r2, r2 + ln4)
    return {"subject": subject, "issuer": issuer, "not_before": nb, "not_after": na, "ca": _is_ca(b, r2, tbs_end)}, end


def _is_ca(b, start, end):
    """basicConstraints（2.5.29.19）的 cA 是否为 TRUE。扩展结构：OID、可选的 critical BOOLEAN、OCTET STRING{SEQUENCE{cA BOOLEAN?, …}}；
    critical 也编码成 01 01 ff，所以要按结构读，不能在 OID 后面直接搜。"""
    i = b.find(b"\x06\x03\x55\x1d\x13", start, end)
    if i < 0:
        return False
    i += 5
    if b[i] == 0x01:
        _t, p, ln = _tlv(b, i)
        i = p + ln
    if b[i] != 0x04:
        return False
    _t, p, ln = _tlv(b, i)
    inner = b[p:p + ln]
    if not inner or inner[0] != 0x30:
        return False
    _t, q, _ln = _tlv(inner, 0)
    return inner[q:q + 3] == b"\x01\x01\xff"


def certs_in_blob(b):
    out, i = [], 0
    while True:
        i = b.find(b"\x30\x82", i)
        if i < 0 or i + 4 > len(b):
            return out
        try:
            c, end = parse_cert(b, i)
            out.append(c)
            i = end
        except (ValueError, IndexError, UnicodeDecodeError):
            i += 1


def certs_in_file(tools: pathlib.Path, path: pathlib.Path, passwords):
    data = path.read_bytes()
    found = certs_in_blob(data)
    for m in re.finditer(rb"-----BEGIN CERTIFICATE-----(.*?)-----END CERTIFICATE-----", data, re.S):
        try:
            found += certs_in_blob(base64.b64decode(re.sub(rb"[^A-Za-z0-9+/=]", b"", m.group(1))))
        except (ValueError, TypeError):
            pass
    if path.suffix.lower() in (".p12", ".pfx"):
        if str(tools) not in sys.path:
            sys.path.insert(0, str(tools))
        from fmtkit import extract as X  # noqa: WPS433
        for pw in passwords:
            cap, orig = [], X._pbes2_decrypt

            def spy(alg, enc, password, _orig=orig, _cap=cap):
                o = _orig(alg, enc, password)
                _cap.append(o)
                return o
            X._pbes2_decrypt = spy
            try:
                X._extract_p12(data, path.name, X.Extraction(password=pw))
            except Exception:  # noqa: BLE001
                pass
            finally:
                X._pbes2_decrypt = orig
            got = [c for blob in cap for c in certs_in_blob(blob)]
            if got:
                found += got
                break
    uniq = {}
    for c in found:
        uniq[(c["subject"], c["issuer"], c["not_before"], c["not_after"])] = c
    return list(uniq.values())


_CERT_EXT = r"(?:p12|pfx|jks|pem|crt|cer|der)"
_REG_DATE = re.compile(r"(?:到期|有效期至|过期)\s*[:：]?\s*(20\d\d)-(\d\d)(?:-(\d\d))?")
_TABLE_DATE = re.compile(r"\|\s*(20\d\d)-(\d\d)(?:-(\d\d))?\s*\|")


def check_registers(tools: pathlib.Path, corpus: pathlib.Path, manifest: dict):
    files = {e["path"] for e in manifest.get("files", [])}
    creds = [x["value"] for e in manifest.get("files", []) for x in e.get("planted") or []
             if isinstance(x, dict) and x.get("type") == "credential" and isinstance(x.get("value"), str)]
    probs, checked = [], []
    for e in manifest.get("files", []):
        if not e["path"].lower().endswith(".txt"):
            continue
        text = (corpus / e["path"]).read_bytes().decode("utf-8", "replace")
        for line in text.splitlines():
            paths = [p for p in re.findall(r"[^\s|（(]+\." + _CERT_EXT + r"\b", line) if p in files]
            if len(paths) != 1:
                continue
            m = _REG_DATE.search(line) or _TABLE_DATE.search(line)
            if not m:
                continue
            target = paths[0]
            own = [x["value"] for x in sum((f.get("planted") or [] for f in manifest["files"]), [])
                   if isinstance(x, dict) and x.get("type") == "credential" and target in str(x.get("note") or "")]
            certs = certs_in_file(tools, corpus / target, own + [c for c in creds if c not in own])
            leaves = [c for c in certs if not c["ca"]]
            want = "-".join(g for g in m.groups() if g)
            if len(leaves) != 1:
                probs.append("%s 写 %s 到期 %s，但从该文件取到 %d 张叶证书，无法比较" % (e["path"], target, want, len(leaves)))
                continue
            got = leaves[0]["not_after"].astimezone(TZ8)
            have = got.strftime("%Y-%m-%d") if m.group(3) else got.strftime("%Y-%m")
            checked.append("%s：%s 登记 %s，证书 %s" % (e["path"], target, want, got.strftime("%Y-%m-%d")))
            if have != want:
                probs.append("%s 写 %s 到期 %s，叶证书 notAfter 是 %s（+08:00）" % (e["path"], target, want, got.strftime("%Y-%m-%d")))
    return probs, checked


# ======================================================================================== 报告
def check_report(ws: pathlib.Path, ind: str, findings: list):
    probs = []
    rp, base = ws / "testdata" / "reports" / (ind + ".md"), ws / "_baseline" / "reports" / (ind + ".md")
    if not rp.is_file():
        return ["缺少 testdata/reports/%s.md" % ind], {}
    text = rp.read_text(encoding="utf-8-sig", errors="replace").replace("\r\n", "\n")
    old = base.read_text(encoding="utf-8-sig", errors="replace").replace("\r\n", "\n") if base.is_file() else ""
    i = text.find("\n## 第二轮修复记录")
    if i < 0:
        probs.append("报告里没有“## 第二轮修复记录”一节")
        return probs, {}
    if old and text[:i].rstrip() != old.rstrip():
        probs.append("上一轮报告的内容被改动（只能在末尾追加两节）")
    j = text.find("\n## ", i + 3)
    sec = text[i:j if j > 0 else len(text)]
    if "\n## 第二轮验收结果" not in text[i:]:
        probs.append("报告里没有“## 第二轮验收结果”一节")
    lines = {}
    for f in findings:
        hit = [ln.strip() for ln in sec.splitlines() if re.search(r"(?<![A-Za-z0-9_-])%s(?![A-Za-z0-9_-])" % re.escape(f["id"]), ln)]
        if hit:
            lines[f["id"]] = hit[0]
        if f.get("test_impact", "必修") != "必修":
            continue                                   # 可选条目：修了的可以列，没修的不用写
        if not hit:
            probs.append("修复记录里没有必修条目 %s" % f["id"])
        elif "已修" not in hit[0]:
            probs.append("%s 是必修条目，修复记录那一行没有写“已修”" % f["id"])
    return probs, lines


# ======================================================================================== 跨行业
def xindustry_new(base: dict, new: dict):
    key = lambda g: frozenset(tuple(x) for x in g.get("example", []))  # noqa: E731
    seen = {key(g) for g in base.get("shared_sentences", [])}
    sents = [g for g in new.get("shared_sentences", []) if key(g) not in seen]
    pairs_b = {(p["a"], p["b"]) for p in base.get("similar_scenarios", []) if p["ratio"] >= 0.65}
    pairs = [p for p in new.get("similar_scenarios", []) if p["ratio"] >= 0.65 and (p["a"], p["b"]) not in pairs_b]
    return sents, pairs


# ======================================================================================== 主流程
def main() -> int:
    ap = argparse.ArgumentParser(description="第二轮修复交付物的验收")
    ap.add_argument("delivery", help="testdata-fix-round2-result.zip 或它解开后的目录")
    ap.add_argument("--out", required=True, help="输出目录（不存在或为空）")
    ap.add_argument("--bundle", default=None, help="基线：testdata-round2-bundle.zip 或它解开后的目录")
    ap.add_argument("--industries", default=",".join(ALL))
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--skip-windows-check", action="store_true")
    ap.add_argument("--skip-xindustry", action="store_true")
    a = ap.parse_args()
    inds = [x.strip() for x in a.industries.split(",") if x.strip()]
    bad = [x for x in inds if x not in ALL]
    if bad:
        print("不认识的行业：%s" % bad, file=sys.stderr)
        return 2
    out = pathlib.Path(a.out).resolve()
    if out.exists() and any(out.iterdir()):
        print("输出目录不是空的：%s" % out, file=sys.stderr)
        return 2
    bundle = pathlib.Path(a.bundle).resolve() if a.bundle else find_default_bundle()
    if bundle is None:
        print("找不到基线，请用 --bundle 指定 testdata-round2-bundle.zip", file=sys.stderr)
        return 2
    ws = out / "ws"
    for d in (ws, out / "logs", out / "review"):
        d.mkdir(parents=True, exist_ok=True)
    try:
        info = prepare(bundle, pathlib.Path(a.delivery).resolve(), ws)
    except (Fatal, OSError, zipfile.BadZipFile) as e:
        print("准备工作区失败：%s" % e, file=sys.stderr)
        return 2
    tools, py = ws / "testdata" / "tools", sys.executable
    S = {"started": time.strftime("%Y-%m-%d %H:%M:%S"), "industries": inds, "workspace": info, "per": {}, "problems": [], "notes": []}
    P = S["problems"]

    def problem(where, msg):
        P.append({"where": where, "msg": msg})

    for name, why in info["rejected"]:
        problem("交付物", "%s：%s（未解出）" % (name, why))
    for ind in inds:
        if "testdata/generators/%s.py" % ind not in info["delivered"]:
            problem(ind, "交付物里没有 testdata/generators/%s.py（第 7 节要求 12 个行业全部放入），按基线版本验" % ind)
    for need in ("testdata/reports/fix-round2-summary.md", "testdata/reports/entity/summary.md"):
        if need not in info["delivered"]:
            problem("交付物", "缺少 %s" % need)
    for ind in inds:
        if "testdata/reports/entity/%s.md" % ind not in info["delivered"]:
            problem(ind, "缺少新实体类型补充的行业报告 testdata/reports/entity/%s.md" % ind)
    gch = generator_changes(ws)
    delivered_gen = {k[len("testdata/generators/"):] for k in info["delivered"] if k.startswith("testdata/generators/")}
    gch["not_delivered"] = sorted(k for k in tree_digest(ws / "_baseline" / "generators") if delivered_gen and k not in delivered_gen)
    if gch["not_delivered"]:
        S["notes"].append({"where": "生成脚本", "msg": "基线里有、交付物里没有的 %d 个文件按基线版本使用：%s" % (
            len(gch["not_delivered"]), "、".join(gch["not_delivered"][:10]))})
    S["generators"] = gch
    for k in gch["lib"]:
        problem("_lib", "testdata/generators/%s 与基线不同（6.10：不动 _lib/）" % k)
    print("工作区就绪：交付文件 %d 个，拒绝 %d 个；生成脚本改动 %d、新增 %d、删除 %d" % (
        len(info["delivered"]), len(info["rejected"]), len(gch["changed"]), len(gch["added"]), len(gch["removed"])), flush=True)

    # 1-2. 生成、确定性、validate、winpath、profile
    def safe_gen(i):
        try:
            return gen_and_check(ws, out, i)
        except Exception as e:  # noqa: BLE001 — 记成问题，不中断整个验收
            import traceback
            (out / "logs" / (i + ".harness_error.log")).write_text(traceback.format_exc(), encoding="utf-8")
            return {"industry": i, "gen": {"rc": [-1, -1], "sec": [0, 0], "files": 0, "tail": ["验收脚本出错：%r" % e]},
                    "determinism": {"ok": False, "differ": [], "n_differ": 0}}

    with cf.ThreadPoolExecutor(max_workers=max(1, a.jobs)) as ex:
        for r in ex.map(safe_gen, inds):
            S["per"][r["industry"]] = r
            g = r["gen"]
            print("%-15s 生成 %s 确定性 %s validate %s winpath %s" % (
                r["industry"], g["rc"], "一致" if r["determinism"]["ok"] else "不一致",
                r.get("validate", {}).get("rc"), r.get("winpath", {}).get("rc")), flush=True)
    for ind in inds:
        r = S["per"][ind]
        if r["gen"]["rc"] != [0, 0]:
            problem(ind, "生成失败（退出码 %s，见 logs/%s.gen*.log）" % (r["gen"]["rc"], ind))
            continue
        if not r["determinism"]["ok"]:
            problem(ind, "两次生成不一致：%d 个文件，如 %s" % (r["determinism"]["n_differ"], r["determinism"]["differ"][:3]))
        if r.get("validate", {}).get("rc") != 0:
            problem(ind, "validate --strict 不通过（见 logs/%s.validate.log）：%s" % (ind, " / ".join(r["validate"]["tail"][-2:])))
        if r.get("winpath", {}).get("rc") != 0:
            problem(ind, "winpath_check 不通过：%s" % " / ".join(r["winpath"]["tail"]))
        if not r["gen"].get("quota_ok"):
            problem(ind, "生成输出里没有“数量与篇幅下限：全部满足”（下限自检没过或被关掉了，见 logs/%s.gen2.log）" % ind)
        if r.get("profile", {}).get("rc") != 0:
            problem(ind, "coverage --profile 不达标（新实体类型缺口，见 logs/%s.profile.log）：%s" % (ind, " / ".join(r.get("profile", {}).get("tail", []))))
    ok_inds = [i for i in inds if S["per"][i]["gen"]["rc"] == [0, 0]]
    if not a.skip_windows_check:
        for ind in ok_inds:
            rc, o, t = run([py, "-m", "fmtkit._selftest.windows_check", str(ws / "testdata" / "corpus" / ind)], tools,
                           out / "logs" / (ind + ".windows.log"), timeout=3600)
            S["per"][ind]["windows_check"] = {"rc": rc, "sec": t, "tail": tail(o, 4)}
            if rc != 0:
                problem(ind, "windows_check 不通过：%s" % " / ".join(tail(o, 2)))
            print("%-15s windows_check %s（%s 秒）" % (ind, rc, t), flush=True)
    if len(inds) == len(ALL) and len(ok_inds) == len(ALL):
        rc, o, _ = run([py, "-m", "fmtkit.coverage", str(ws / "testdata" / "corpus"), "--markdown"], tools, out / "logs" / "coverage.md.log")
        S["coverage"] = {"rc": rc, "tail": tail(o, 3)}
        if rc != 0:
            problem("coverage", "coverage --markdown 退出码 %s（见 logs/coverage.md.log）" % rc)

    # 3-7. 逐行业的范围、残留、known_hosts、登记表、报告
    rs_cmd = [py, "-I", str(ws / "scripts" / "residue_scan.py")]
    for ind in ok_inds:
        try:
            post_checks(ws, out, ind, S, problem, rs_cmd, gch, tools)
        except Exception as e:  # noqa: BLE001 — 记成问题，不中断整个验收
            import traceback
            (out / "logs" / (ind + ".harness_error.log")).write_text(traceback.format_exc(), encoding="utf-8")
            problem(ind, "验收脚本在本行业的检查里出错（%r，见 logs/%s.harness_error.log），这一行业的结论不完整" % (e, ind))

    # 8. 跨行业
    if not a.skip_xindustry and len(inds) == len(ALL) and len(ok_inds) == len(ALL):
        xb, xn = out / "logs" / "xindustry.reference.json", out / "logs" / "xindustry.new.json"
        run([py, "-I", str(ws / "scripts" / "xindustry.py"), str(tools), str(ws / "reference" / "corpus"), ",".join(ALL), str(xb)],
            ws, out / "logs" / "xindustry.reference.log")
        run([py, "-I", str(ws / "scripts" / "xindustry.py"), str(tools), str(ws / "testdata" / "corpus"), ",".join(ALL), str(xn)],
            ws, out / "logs" / "xindustry.new.log")
        try:
            sents, pairs = xindustry_new(json.loads(xb.read_text(encoding="utf-8")), json.loads(xn.read_text(encoding="utf-8")))
            S["xindustry"] = {"new_shared_sentences": sents, "new_similar_pairs": pairs}
            for g in sents:
                problem("跨行业", "新增相同句子（%s）：%s" % ("、".join(g["industries"]), g["example"][0][2] if g["example"] else ""))
            for p in pairs:
                problem("跨行业", "新增相似场景 %.2f：%s ↔ %s" % (p["ratio"], p["a"], p["b"]))
        except (OSError, ValueError, KeyError) as e:
            problem("跨行业", "xindustry 结果读不出：%s" % e)

    S["finished"] = time.strftime("%Y-%m-%d %H:%M:%S")
    (out / "summary.json").write_text(json.dumps(S, ensure_ascii=False, indent=1, default=str), encoding="utf-8")
    write_summary(out / "summary.md", S)
    print("\n结果：%s（详见 %s）" % ("机器能判的项目全部通过" if not P else "%d 个问题" % len(P), out / "summary.md"))
    return 1 if P else 0


def post_checks(ws, out, ind, S, problem, rs_cmd, gch, tools):
    """单个行业生成成功后的检查：改动范围、残留扫描、known_hosts、证书登记表、报告格式，并写复核材料。"""
    py = sys.executable
    r = S["per"][ind]
    ref, new = ws / "reference" / "corpus" / ind, ws / "testdata" / "corpus" / ind
    findings = json.loads((ws / "round2" / "findings" / (ind + ".json")).read_text(encoding="utf-8"))["findings"]
    allowed = sorted({p for f in findings for p in finding_files(f)})
    cd = [py, "-I", str(ws / "scripts" / "corpus_diff.py"), str(ref), str(new), "--json", str(out / "logs" / (ind + ".corpus_diff.json"))]
    for p in allowed:
        cd += ["--allow", p]
    rc, o, _ = run(cd, ws, out / "logs" / (ind + ".corpus_diff.log"))
    changes = corpus_changes(ref, new)
    added = sorted(p for p, v in changes.items() if "新增文件" in v or "manifest 新增条目" in v)
    for p in added:
        if not ("新增文件" in changes[p] and "manifest 新增条目" in changes[p]):
            problem(ind, "新增文件与 manifest 对不上：%s（%s）" % (p, "；".join(changes[p])))
    undeclared = {p: v for p, v in changes.items() if p not in allowed and p not in added}
    r["scope"] = {"corpus_diff_rc": rc, "changed": len(changes) - len(added), "added": added, "undeclared": undeclared}
    for p, v in sorted(undeclared.items()):
        problem(ind, "清单之外的变化（需在报告偏离说明里有理由）：%s（%s）" % (p, "；".join(v)))
    for p, v in sorted(changes.items()):
        if p in allowed:
            dels = [m for m in v if m.startswith(_DELETION)]
            if dels:
                problem(ind, "清单文件上出现删除（6.2：修复不是删除）：%s（%s）" % (p, "；".join(dels)))
            for m in v:
                if m.startswith("risks 去掉"):
                    S["notes"].append({"where": ind, "msg": "%s：%s（核对是否为 finding 要求）" % (p, m)})
    untouched = []
    for f in findings:
        fs = finding_files(f)
        n = sum(1 for p in fs if p in changes)
        f["_changed"] = n
        if n == 0:
            untouched.append(f["id"])
    r["scope"]["untouched"] = untouched
    impact = {f["id"]: f.get("test_impact", "必修") for f in findings}
    for fid in list(untouched):
        if fid in TOOLKIT_ONLY:
            untouched.remove(fid)
            f = next(x for x in findings if x["id"] == fid)
            bad = [m for p in finding_files(f) for m in TOOLKIT_ONLY[fid](new, p)]
            for m in bad:
                problem(ind, "%s：%s" % (fid, m))
            if not bad:
                S["notes"].append({"where": ind, "msg": "%s 由新工具包修好（reference 已含），直接检查通过" % fid})
        elif impact[fid] != "必修":
            untouched.remove(fid)                      # 可选条目没改是允许的
        else:
            problem(ind, "必修条目 %s 的文件一个都没变" % fid)
    r["scope"]["optional_fixed"] = sorted(f["id"] for f in findings if impact[f["id"]] != "必修" and f["_changed"])
    rc, o, _ = run(rs_cmd + [str(new), "--json", str(out / "logs" / (ind + ".residue.json")), "--show-legit"], ws,
                   out / "logs" / (ind + ".residue.log"))
    r["residue"] = {"rc": rc, "tail": tail(o, 3)}
    if rc == 1:
        S["notes"].append({"where": ind, "msg": "residue_scan 还有非白名单命中（默认值残留属可选项，见 logs/%s.residue.log）" % ind})
    elif rc != 0:
        problem(ind, "residue_scan 运行出错（退出码 %s，见 logs/%s.residue.log）" % (rc, ind))
    man = json.loads((new / "manifest.json").read_text(encoding="utf-8-sig"))
    kh, n_kh = check_known_hosts(new, man)
    r["known_hosts"] = {"hashed_lines": n_kh, "problems": kh}
    for m in kh:
        problem(ind, "known_hosts：" + m)
    reg, reg_ok = check_registers(tools, new, man)
    r["registers"] = {"checked": reg_ok, "problems": reg}
    for m in reg:
        S["notes"].append({"where": ind, "msg": "证书登记表（可选项，参考）：" + m})
    rep, lines = check_report(ws, ind, findings)
    r["report"] = {"problems": rep}
    for m in rep:
        problem(ind, "报告：" + m)
    write_review(out / "review" / (ind + ".md"), ind, findings, lines, changes, gch, r)
    print("%-15s 范围：变化 %d、新增 %d、未声明 %d、未动必修 %d；残留 %s；known_hosts 问题 %d；报告问题 %d" % (
        ind, len(changes) - len(added), len(added), len(undeclared), len(untouched), rc, len(kh), len(rep)), flush=True)



def write_review(path: pathlib.Path, ind, findings, lines, changes, gch, r):
    L = ["# %s 第二轮复核材料" % ind, "",
         "自动检查：validate %s，winpath %s，windows_check %s，残留扫描 %s，known_hosts 问题 %d，登记表问题 %d，报告问题 %d。" % (
             r.get("validate", {}).get("rc"), r.get("winpath", {}).get("rc"), r.get("windows_check", {}).get("rc", "未跑"),
             r.get("residue", {}).get("rc"), len(r["known_hosts"]["problems"]), len(r["registers"]["problems"]), len(r["report"]["problems"])),
         "", "本行业改动过的生成脚本：" + ("、".join(k for k in gch["changed"] + gch["added"] if k.startswith(ind)) or "无"), "",
         "新增文件（新实体类型补充，%d 个；内容与埋设值按 testdata-entity-addendum.md 第 11 节第 9 项抽查）：%s" % (
             len(r["scope"].get("added", [])), "、".join(r["scope"].get("added", [])[:40]) or "无"), ""]
    for f in findings:
        L += ["## %s〔%s · %s〕" % (f["id"], f.get("test_impact", "必修"), f["severity"]), "",
              "- 文件：" + "；".join("%s%s" % (p, "（%s）" % "；".join(changes[p]) if p in changes else "（未变）") for p in finding_files(f)),
              "- 对方记录：" + lines.get(f["id"], "（缺）"),
              "- 问题：" + f["issue"], "- 建议：" + f["fix"], ""]
    path.write_text("\n".join(L) + "\n", encoding="utf-8")


def write_summary(path: pathlib.Path, S):
    L = ["# 第二轮交付物验收结果", "", "开始 %s，结束 %s；基线 %s；交付物 %s。" % (
        S["started"], S["finished"], S["workspace"]["bundle"], S["workspace"]["delivery"]), ""]
    L += ["| 行业 | 生成 | 确定性 | validate | winpath | windows_check | profile | 变化 / 新增 / 未声明 | 未动必修 | 残留扫描 | known_hosts | 报告 |",
          "|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for ind in S["industries"]:
        r = S["per"].get(ind, {})
        sc = r.get("scope", {})
        L.append("| %s | %s | %s | %s | %s | %s | %s | %s / %s / %s | %s | %s | %s | %s |" % (
            ind, r.get("gen", {}).get("rc"), "一致" if r.get("determinism", {}).get("ok") else "不一致",
            r.get("validate", {}).get("rc", "-"), r.get("winpath", {}).get("rc", "-"), r.get("windows_check", {}).get("rc", "-"),
            r.get("profile", {}).get("rc", "-"),
            sc.get("changed", "-"), len(sc.get("added", [])) if sc else "-", len(sc.get("undeclared", {})) if sc else "-",
            len(sc.get("untouched", [])) if sc else "-",
            r.get("residue", {}).get("rc", "-"), len(r.get("known_hosts", {}).get("problems", [])) if r.get("known_hosts") else "-",
            len(r.get("report", {}).get("problems", [])) if r.get("report") else "-"))
    g = S.get("generators", {})
    L += ["", "生成脚本：改动 %d 个、新增 %d 个、删除 %d 个；_lib 改动 %d 个。" % (
        len(g.get("changed", [])), len(g.get("added", [])), len(g.get("removed", [])), len(g.get("lib", [])))]
    L += ["", "## 问题（%d 条）" % len(S["problems"]), ""]
    L += ["- [%s] %s" % (p["where"], p["msg"]) for p in S["problems"]] or ["- 无"]
    L += ["", "## 需人工看的说明（%d 条，不影响退出码）" % len(S["notes"]), ""]
    L += ["- [%s] %s" % (p["where"], p["msg"]) for p in S["notes"]] or ["- 无"]
    L += ["", "判不了的部分（数字关系、叙事一致、姓名与性别是否相称等）见 review/<行业>.md，逐条人工或子 agent 复核。", ""]
    path.write_text("\n".join(L), encoding="utf-8")


if __name__ == "__main__":
    sys.exit(main())
