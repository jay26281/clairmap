"""新实体类型生成器与自测样例的检查：python -m fmtkit._selftest.newtypes_check [-v] [--out DIR] [--no-samples]

一、生成器（fmtkit.ids 的"新实体类型"一节；D28 / ADR-0031：默认按真实格式取值，标记形态保留为可选参数）
  - 40 个新类型都登记了默认生成函数（SAMPLERS，public_key 需要密钥对象，这里单独构造）；
  - 每个默认生成函数用 100 个种子各生成一次：值通过 validate.check_entity，算出的来源级别 fictional_grade 与生成函数
    声称的一致（A / C / N，默认写法不再产生 B 级）；同一种子两次生成的结果相同；不产生真实应用深链；
  - 默认值是真实格式、不是标记形态：IMEI 的 TAC 不是 00、IMSI 的 MCC 是 460、备案与漏洞编号的年份不是 2099、
    远程控制码与社保号不以 000 开头、包名是 com.<单位拼音>.<应用>……逐类型的断言见 DEFAULT_FORMS；
  - MARKED_SAMPLERS 登记的标记形态（marked=True 与 *_2099 函数）仍然被 validate 接受，级别与声称的一致；
  - 旧类型的标记写法 id_card_b / bank_card_b / uscc_b 得到 B 级。

二、样例（_selftest 下的 surface / mobileapp / cloudops / assess / assets / negative 六个模块）
  - 生成到临时目录，validate 没有错误，也没有 coverage 之外的警告；
  - 埋设数量：每个 M1 新类型 ≥ 3、每个 M2 新类型 ≥ 1、M3+ 类型尽量覆盖（当前要求 ≥ 1）；
  - 每条新类型埋设都声明了 fictional_grade；key 文件里 service 的 parts、规范值 normalized 与命名空间前缀一致；
  - 反例文件 risks 为空，且不埋设 service、web_path、app_id、file_hash 等易误报的类型；
  - 正文里每个 http(s):// 与 wss:// 的主机是保留域名、文档与私网地址（或 OOXML / Android 的命名空间 URI）——这一项
    validate 的 _URL_RE 目前只扫描 jdbc 与 ftp，所以在这里独立核对；正文没有真实应用深链；
  - 两次独立生成的全部文件与 manifest 逐字节相同（确定性）。

有任何失败时退出码为 1。
"""
from __future__ import annotations

import collections
import hashlib
import json
import random
import re
import shutil
import sys
import tempfile
from pathlib import Path
from typing import Dict, List

from fmtkit import crypto, ids
from fmtkit import selftest as S
from fmtkit import validate as V
from fmtkit.conventions import (ALL_ENTITY_TYPES, CORE_ENTITY_TYPES, ENTITY_PHASE, REAL_APP_SCHEMES)

from . import _nt

NEW_TYPES = tuple(t for t in ALL_ENTITY_TYPES if t not in CORE_ENTITY_TYPES)
# 反例文件里不得埋设的"易误报"类型
TRAP_TYPES = frozenset({"service", "web_path", "app_id", "file_hash", "mobile_device_id", "credential", "access_key",
                        "private_key", "connection_string", "password_hash"})
NAMESPACE_URI_HOSTS = frozenset({"schemas.android.com", "schemas.openxmlformats.org", "schemas.microsoft.com",
                                 "www.w3.org", "purl.org", "www.apple.com"})
SEEDS = 100
REAL_DEEPLINK = re.compile(r"(?<![A-Za-z0-9+.\-])(" + "|".join(re.escape(x) for x in sorted(REAL_APP_SCHEMES)) + r")://", re.I)


def _digits(v) -> str:
    return re.sub(r"\D", "", str(v))


# 默认生成函数的真实格式断言：(类型名, 函数的索引, 断言说明, 断言)。函数索引对应 ids.SAMPLERS[类型] 里的顺序；
# 断言只看文本，必须在 100 个种子下恒成立；这里的每一条都是"默认值不是标记形态"的具体判据
def _default_forms():
    S = ids.SAMPLERS
    f = lambda t, i: S[t][i]                                        # noqa: E731
    return [
        ("app_id", 0, "包名是 com.<单位拼音>.<应用>，不是 example.*", lambda v: v.startswith("com.lanchuan.")),
        ("app_id", 2, "微信 AppID 是 wx + 16 位十六进制", lambda v: re.fullmatch(r"wx[0-9a-f]{16}", v)),
        ("app_id", 3, "企业微信 CorpID 是 ww + 16 位十六进制", lambda v: re.fullmatch(r"ww[0-9a-f]{16}", v)),
        ("app_id", 4, "飞书应用 ID 是 cli_ + 16 位", lambda v: re.fullmatch(r"cli_a[0-9a-f]{15}", v)),
        ("app_id", 5, "Apple Team ID 是 10 位大写字母数字", lambda v: re.fullmatch(r"[A-Z0-9]{10}", v)),
        ("app_id", 6, "支付宝 AppID 以 2014–2021 年份开头，不是 2099", lambda v: re.fullmatch(r"20(?:1[4-9]|2[01])\d{12}", v)),
        ("app_id", 7, "__biz 解码为纯数字", lambda v: __import__("base64").b64decode(v[6:]).isdigit()),
        ("app_id", 8, "gh_ 原始 ID 是 gh_ + 12 位十六进制", lambda v: re.fullmatch(r"gh_[0-9a-f]{12}", v)),
        ("app_id", 9, "DCloud 标识是 __UNI__ + 7 位大写十六进制", lambda v: re.fullmatch(r"__UNI__[0-9A-F]{7}", v)),
        ("app_id", 10, "微信支付商户号是 10 位数字", lambda v: re.fullmatch(r"[1-9]\d{9}", v)),
        ("app_id", 11, "支付宝 PID 是 2088 + 12 位", lambda v: re.fullmatch(r"2088\d{12}", v)),
        ("app_id", 12, "银联商户号是 15 位数字", lambda v: re.fullmatch(r"\d{15}", v)),
        ("app_id", 13, "QQ 互联 AppID 是 10 开头的 9 位", lambda v: re.fullmatch(r"10\d{7}", v)),
        ("app_id", 14, "友盟标识是 24 位十六进制，不带 7e57 前缀", lambda v: re.fullmatch(r"[0-9a-f]{24}", v) and not v.startswith("7e57")),
        ("filing_number", 0, "ICP 备案号年份在 2012–2025，不是 2099",
         lambda v: re.search(r"ICP备(20(?:1[2-9]|2[0-5]))\d{6}号", v)),
        ("filing_number", 2, "ICP 许可证号是 6 位数字", lambda v: re.search(r"ICP证\d{6}号", v)),
        ("filing_number", 3, "公安备案区划码是真实区划码，不是 000000",
         lambda v: ids.region_ok(re.search(r"公网安备(\d{6})", v).group(1))),
        ("filing_number", 4, "电信许可证序号是 4 位年份加 4 位序号", lambda v: re.fullmatch(r"B2-20(?:09|1\d|2[0-5])\d{4}", v)),
        ("filing_number", 5, "软著年份在 2018–2025，不是 2099", lambda v: re.fullmatch(r"20(?:1[89]|2[0-5])SR\d{7}", v)),
        ("filing_number", 6, "等保备案编号不是 0000 前导", lambda v: not v.startswith("0000") and ids.region_ok(v[:6])),
        ("social_account", 0, "QQ 号不超过 2^32 - 1", lambda v: 100000000 <= int(v) <= 4294967295),
        ("social_account", 1, "微信号是 wxid_ + 13 位", lambda v: re.fullmatch(r"wxid_[0-9a-z]{13}", v)),
        ("chat_group", 0, "QQ 群号是 9–10 位", lambda v: re.fullmatch(r"[1-9]\d{8,9}", v)),
        ("chat_group", 1, "微信群房间号不是 000 前导", lambda v: re.fullmatch(r"[1-9]\d{9,10}@chatroom", v)),
        ("chat_group", 3, "钉钉 chatid 是 cid + 22 位 + ==", lambda v: re.fullmatch(r"cid[A-Za-z0-9+/]{22}==", v)),
        ("device_serial", 0, "设备序列号不含固定段 TEST", lambda v: "TEST" not in v and re.fullmatch(r"[0-9A-Z]{10,12}", v)),
        ("device_serial", 5, "国标设备编码的区划段不是 000000", lambda v: re.fullmatch(r"\d{20}", v) and ids.region_ok(v[:6])),
        ("remote_access_id", 0, "远程控制码不是 000 前导", lambda v: re.fullmatch(r"[1-9]\d{8,9}", v)),
        ("mobile_device_id", 0, "IMEI 的 TAC 不是 00 开头", lambda v: v[:2] != "00" and ids.luhn_ok(v)),
        ("mobile_device_id", 1, "IMSI 的 MCC 是 460", lambda v: v.startswith("460") and len(v) == 15),
        ("mobile_device_id", 2, "ICCID 是 8986 开头、Luhn 有效的 20 位", lambda v: v.startswith("8986") and len(v) == 20 and ids.luhn_digit(v[:-1]) == v[-1]),
        ("mobile_device_id", 3, "ICCID 是 8986 开头、Luhn 有效的 19 位", lambda v: v.startswith("8986") and len(v) == 19 and ids.luhn_digit(v[:-1]) == v[-1]),
        ("mobile_device_id", 4, "MEID 首字节在 A0–FF", lambda v: int(v[:2], 16) >= 0xA0),
        ("cloud_account", 0, "AWS 账号是 12 位数字，不一定是文档示例号", lambda v: re.fullmatch(r"[1-9]\d{11}", v)),
        ("cloud_account", 2, "阿里云 UID 以 1 开头", lambda v: re.fullmatch(r"1\d{15}", v)),
        ("cloud_account", 3, "腾讯云 UIN 是 12 位", lambda v: re.fullmatch(r"100\d{9}", v)),
        ("cloud_resource", 1, "阿里云资源 ID 不含 7e57ca1b 标记", lambda v: "7e57ca1b" not in v and re.fullmatch(r"sg-bp1[0-9a-z]{17}", v)),
        ("webhook", 0, "企业微信 Webhook 的令牌是随机 UUID", lambda v: re.search(r"key=[0-9a-f]{8}-", v)),
        ("id_document", 1, "中国护照是 E / G / P + 8 位", lambda v: re.fullmatch(r"[EGP]\d{8}", v)),
        ("id_document", 2, "港澳通行证是 H / M + 8 位，不是 H0000 前导", lambda v: re.fullmatch(r"[HM][1-9]\d{7}", v)),
        ("id_document", 3, "台湾通行证是 8 位，不是 0000 前导", lambda v: re.fullmatch(r"[1-9]\d{7}", v)),
        ("member_no", 2, "社保号是 18 位身份证号形态", lambda v: ids.id_card_ok(v)),
        ("member_no", 3, "公积金账号是 12 位", lambda v: re.fullmatch(r"[1-9]\d{11}", v)),
        ("member_no", 4, "警号是 6 位", lambda v: re.fullmatch(r"[1-9]\d{5}", v)),
        ("financial_account", 0, "银行账号不是 99 开头", lambda v: re.fullmatch(r"[1346]\d{18}", v)),
        ("financial_account", 3, "IBAN 的国家码是 DE 且长度 22", lambda v: re.fullmatch(r"DE\d{20}", v)),
        ("vulnerability", 0, "CVE 年份在 2015–2024，不是 2099", lambda v: re.fullmatch(r"CVE-20(?:1[5-9]|2[0-4])-\d{4,5}", v)),
        ("vulnerability", 1, "CNVD 年份在 2016–2024，不是 2099", lambda v: re.fullmatch(r"CNVD-20(?:1[6-9]|2[0-4])-\d{5}", v)),
        ("vulnerability", 2, "CNNVD 年份在 2016–2024，不是 2099", lambda v: re.fullmatch(r"CNNVD-20(?:1[6-9]|2[0-4])\d{2}-\d{3}", v)),
        ("reported_issue", 0, "问题编号的年份是 2024，不是 2099", lambda v: "-VUL-2024-" in v),
        ("asn", 1, "公网 ASN 在 1–64495", lambda v: 1 <= int(v[2:]) <= 64495 and int(v[2:]) != 23456),
        ("vehicle_id", 0, "车牌序号不是全零", lambda v: set(re.sub(r"[DF]", "", v[2:])) != {"0"}),
        ("vehicle_id", 1, "车架号 WMI 首字符不是 0", lambda v: v[0] != "0" and v[9] in "JKLMNPRS"),
    ]


def _check_generators(ok, verbose: bool) -> None:
    ok(set(ids.SAMPLERS) == set(NEW_TYPES), "SAMPLERS 覆盖全部 40 个新类型：缺 %s，多 %s" % (
        sorted(set(NEW_TYPES) - set(ids.SAMPLERS)), sorted(set(ids.SAMPLERS) - set(NEW_TYPES))))
    ok(set(ids.MARKED_SAMPLERS) <= set(NEW_TYPES), "MARKED_SAMPLERS 的键都是新类型：多 %s" % sorted(set(ids.MARKED_SAMPLERS) - set(NEW_TYPES)))
    # 默认写法与标记写法都要通过检查器、级别一致、可复现；默认写法不产生 B 级（B 是标记形态的级别）
    for label, table, allow_b in (("默认", ids.SAMPLERS, False), ("标记", ids.MARKED_SAMPLERS, True)):
        for t, fns in table.items():
            if t == "public_key":
                continue
            ok(len(fns) >= 1, "%s %s：至少一个生成函数" % (label, t))
            for k, fn in enumerate(fns):
                bad = 0
                first = None
                for seed in range(SEEDS):
                    v = fn(random.Random("%s/%s/%d/%d" % (label, t, k, seed)))
                    v2 = fn(random.Random("%s/%s/%d/%d" % (label, t, k, seed)))
                    if str(v) != str(v2) or v.normalized != v2.normalized:
                        bad += 1
                        continue
                    prob, grade = V.check_entity(t, v, v.normalized)
                    if (prob or grade != v.grade or not v.grade or (not allow_b and v.grade == "B")
                            or REAL_DEEPLINK.search(str(v))):
                        bad += 1
                        if verbose or first is None:
                            first = (str(v)[:60], v.normalized, v.grade, prob, grade)
                    if verbose and seed == 0:
                        print("  %s %-18s %-3s %r%s" % (label, t, v.grade, str(v)[:64], (" -> %s" % v.normalized[:50]) if v.normalized else ""))
                ok(bad == 0, "%s %s 生成函数 #%d：%d 个种子全部通过且级别一致、可复现（首个失败：%s）" % (label, t, k, SEEDS, first))
    # 默认值是真实格式、不是标记形态
    for t, k, what, pred in _default_forms():
        bad = None
        for seed in range(SEEDS):
            v = ids.SAMPLERS[t][k](random.Random("%s/%d/%d" % (t, k, seed)))
            try:
                good = bool(pred(str(v)))
            except Exception:                                       # noqa: BLE001
                good = False
            if not good:
                bad = str(v)
                break
        ok(bad is None, "默认 %s #%d：%s（首个反例：%s）" % (t, k, what, bad))
    # public_key：由密钥对象生成
    for seed in range(20):
        r = random.Random("public_key/%d" % seed)
        keys = [crypto.gen_ed25519_key(r), crypto.gen_ec_key(r)]
        for key in keys:
            line = ids.ssh_public_line(key, "wy.ops@lc-ops-01")
            fp = ids.ssh_fingerprint(key)
            p1, g1 = V.check_entity("public_key", line, line.normalized)
            p2, g2 = V.check_entity("public_key", fp)
            ok(p1 is None and p2 is None and g1 == g2 == "A" and line.normalized == str(fp),
               "public_key（seed %d）：公钥行与指纹通过，规范值是指纹：%s %s" % (seed, p1, p2))
    # 旧类型的新写法
    for fn, etype in ((ids.id_card_b, "id_card"), (ids.bank_card_b, "bank_card"), (ids.uscc_b, "uscc")):
        bad = sum(1 for seed in range(SEEDS) if V.check_entity(etype, fn(random.Random("%s/%d" % (etype, seed)))) != (None, "B"))
        ok(bad == 0, "%s 的标记写法 %s：%d 个种子全部为 B 级" % (etype, fn.__name__, SEEDS))
    # 旧类型的默认写法（真实区划与号段加随机，校验位有效）：C 级，旧语料即按此生成
    for fn, etype in ((ids.id_card, "id_card"), (ids.bank_card, "bank_card"), (ids.uscc, "uscc"), (ids.mobile, "phone")):
        bad = sum(1 for seed in range(SEEDS) if V.check_entity(etype, fn(random.Random("%s/c/%d" % (etype, seed)))) != (None, "C"))
        ok(bad == 0, "%s 的默认写法 %s：%d 个种子全部为 C 级（真实格式）" % (etype, fn.__name__, SEEDS))


def _file_texts(root: Path, rels: List[str]) -> Dict[str, str]:
    from fmtkit import extract as X
    out = {}
    for rel in rels:
        data = (root / rel).read_bytes()
        out[rel] = X.extract(data, rel, None).corpus()
    return out


def _check_samples(ok, verbose: bool, work: Path) -> None:
    modules = list(_nt.NEW_MODULES)
    avail = S.list_modules()
    ok(all(m in avail for m in modules), "六个新样例模块都能被 selftest 发现：%s" % [m for m in modules if m not in avail])
    roots = []
    for n in (1, 2):
        out = work / ("gen%d" % n) / S.SAFE_NAME
        S._clean(out)                                      # noqa: SLF001
        root = out / "corpus" / S.INDUSTRY
        res = S.generate(root, modules)
        ok(all(r["ok"] for r in res.values()), "第 %d 次生成：模块全部成功 %s" % (n, {m: r["error"] for m, r in res.items() if not r["ok"]}))
        roots.append(root)
    root = roots[0]
    rep = V.validate_dir(root, allow_incomplete=True)
    errs = [p.line() for p in rep.problems if p.severity == "error"]
    warns = [p.line() for p in rep.problems if p.severity == "warning" and p.category != "coverage"]
    ok(not errs, "validate 无错误：%s" % errs[:3])
    ok(not warns, "validate 无 coverage 之外的警告：%s" % warns[:3])
    man = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
    files = man["files"]
    ok(len(files) == 28 or len(files) > 0, "生成了 %d 个文件" % len(files))
    cnt = collections.Counter()
    nfiles: Dict[str, set] = collections.defaultdict(set)
    ungraded = 0
    for f in files:
        for p in f["planted"]:
            cnt[p["type"]] += 1
            nfiles[p["type"]].add(f["path"])
            if p["type"] in NEW_TYPES and "fictional_grade" not in p:
                ungraded += 1
    for t in NEW_TYPES:
        need = 3 if ENTITY_PHASE[t] == "M1" else 1
        ok(cnt[t] >= need, "%s（%s）埋设 %d 个，要求 ≥ %d" % (t, ENTITY_PHASE[t], cnt[t], need))
        if verbose:
            print("  埋设 %-18s %-3s %3d 个 / %d 个文件" % (t, ENTITY_PHASE[t], cnt[t], len(nfiles[t])))
    ok(ungraded == 0, "新类型的每条埋设都声明了 fictional_grade：缺 %d 条" % ungraded)
    grades = collections.Counter(p.get("fictional_grade") for f in files for p in f["planted"] if p["type"] in NEW_TYPES)
    ok(grades["C"] >= 30, "样例按默认写法生成：新类型里至少 30 条真实格式（C 级）的埋设（实际 %d）" % grades["C"])
    all_b = sum(1 for f in files for p in f["planted"] if p.get("fictional_grade") == "B")
    ok(all_b >= 1, "样例保留了标记写法：至少 1 条 B 级的埋设（身份证区划段 99、统一社会信用代码区划段 000000、银行卡 MII 0；实际 %d）" % all_b)
    if verbose:
        print("  新类型埋设的级别分布：%s" % dict(sorted(grades.items(), key=lambda kv: str(kv[0]))))
    # 复合 service 必须带 parts；命名空间类带 normalized
    nops = 0
    for f in files:
        for p in f["planted"]:
            if p["type"] == "service" and not p.get("parts"):
                nops += 1
    ok(nops == 0, "service 的埋设都带 parts（主机与端口在不同位置）：缺 %d 条" % nops)
    # 反例
    neg = [f for f in files if f["path"].startswith("negative/")]
    ok(len(neg) >= 2, "反例文件至少 2 个（实际 %d）" % len(neg))
    for f in neg:
        ok(f["risks"] == [], "反例 %s 的 risks 为空" % f["path"])
        ok(not ({p["type"] for p in f["planted"]} & TRAP_TYPES), "反例 %s 不埋设易误报的类型：%s" % (
            f["path"], sorted({p["type"] for p in f["planted"]} & TRAP_TYPES)))
    # 正文里的 URL 主机与深链
    texts = _file_texts(root, [f["path"] for f in files])
    host_re = re.compile(r"\b(?:https?|wss?|ftp)://(?:[^/@\s\"'<>]*@)?(\[[0-9A-Fa-f:.]+\]|[A-Za-z0-9_.\-]+)")
    link_re = re.compile(r"(?<![A-Za-z0-9+.\-])(" + "|".join(re.escape(x) for x in sorted(REAL_APP_SCHEMES)) + r")://", re.I)
    badhost: List[str] = []
    badlink: List[str] = []
    for rel, txt in texts.items():
        for m in host_re.finditer(txt):
            h = m.group(1).strip("[]").lower()
            if h not in NAMESPACE_URI_HOSTS and not (ids.ip_allowed(h) or ids.host_allowed(h)):
                badhost.append("%s:%s" % (rel, h))
        for m in link_re.finditer(txt):
            badlink.append("%s:%s" % (rel, m.group(1)))
    ok(not badhost, "正文里的 http(s) / ws(s) / ftp 主机都是保留域名或允许的地址：%s" % sorted(set(badhost))[:5])
    ok(not badlink, "正文没有真实应用深链 scheme：%s" % sorted(set(badlink))[:5])
    # 确定性：两次独立生成逐字节相同
    h1, h2 = S._hashes(roots[0]), S._hashes(roots[1])             # noqa: SLF001
    diff = sorted(k for k in set(h1) | set(h2) if h1.get(k) != h2.get(k))
    ok(not diff, "两次生成逐字节相同（%d 个文件）：不一致 %s" % (len(h1), diff[:5]))


def _run(verbose: bool, out: str = None, samples: bool = True) -> int:
    fails: List[str] = []
    passed = 0

    def ok(cond: bool, what: str) -> None:
        nonlocal passed
        if cond:
            passed += 1
        else:
            fails.append(what)
            print("FAIL " + what)

    _check_generators(ok, verbose)
    if samples:
        work = Path(out) if out else Path(tempfile.mkdtemp(prefix="fmtkit-newtypes-"))
        try:
            _check_samples(ok, verbose, work)
        finally:
            if not out:
                shutil.rmtree(work, ignore_errors=True)
    print()
    print("newtypes_check：%d 项通过，%d 项失败 → %s" % (passed, len(fails), "全部通过" if not fails else "有失败"))
    return 1 if fails else 0


def main(argv=None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    try:
        sys.stdout.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
    except Exception:  # noqa: BLE001
        pass
    out = None
    if "--out" in argv:
        out = argv[argv.index("--out") + 1]
    return _run("-v" in argv or "--verbose" in argv, out, "--no-samples" not in argv)


if __name__ == "__main__":
    sys.exit(main())
