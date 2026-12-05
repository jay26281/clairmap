"""政府行业测试数据生成入口：临澜市政务服务和数据管理局（testdata/corpus/government/）。

运行：python testdata/generators/government.py        （从任何当前目录运行结果相同）
开发时可加 --only 模块名,... 只生成部分模块（跳过完整性核对，不能用于验收）。

流程：核对文件计划（plan.py）→ 清空并重建语料目录 → 各模块生成并逐个 check=True 登记 →
口令复用按真实情况补标并与计划比对 → 汇总核对（埋设值数量、实体类型、复用组、编码）→ gaps → manifest。
"""
from __future__ import annotations

import os
import shutil
import sys
import tempfile
from collections import Counter, defaultdict
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
TESTDATA = HERE.parent
sys.path.insert(0, str(TESTDATA / "tools"))
sys.path.insert(0, str(HERE))
# fmtkit 的慢计算缓存（bcrypt_pbkdf / Argon2）放到系统临时目录，不写进 testdata/tools
os.environ.setdefault("FMTKIT_CACHE", str(Path(tempfile.gettempdir()) / "fmtkit-cache-government"))

from fmtkit import appendix_b as AB  # noqa: E402

from government import plan as PLANMOD  # noqa: E402
from government import profile as PF  # noqa: E402
from government.common import Corpus  # noqa: E402

MODULES = ["g_office", "g_sheets", "g_slides", "g_pdf", "g_images", "g_mail", "g_archive", "g_netops",
           "g_crypto", "g_dev", "g_code", "g_config", "g_logs", "g_text", "g_misc"]
ROOT = TESTDATA / "corpus" / PF.IND


def _reset(root: Path) -> None:
    parts = root.resolve().parts
    if parts[-3:] != ("testdata", "corpus", PF.IND):
        raise SystemExit("拒绝删除：%s 不是 testdata/corpus/%s" % (root, PF.IND))
    if root.exists():
        shutil.rmtree(root)
    root.mkdir(parents=True)


def _encoding_stats(root: Path, files) -> dict:
    """统计文本类文件的编码与换行（GBK/GB18030、UTF-16、CRLF）。"""
    st = defaultdict(list)
    for e in files:
        if AB.category_of_format(e["format"]) in ("Office 新格式", "Office 老格式与 WPS", "PDF", "图片", "压缩包",
                                                   "邮件", "国产版式", "OpenDocument", "图示", "只识别不解析",
                                                   "其他二进制"):
            continue
        data = (root / e["path"]).read_bytes()
        if data[:2] in (b"\xff\xfe", b"\xfe\xff"):
            st["UTF-16"].append(e["path"])
        else:
            try:
                data.decode("utf-8")
            except UnicodeDecodeError:
                st["GBK/GB18030"].append(e["path"])
        if b"\r\n" in data:
            st["CRLF"].append(e["path"])
    return st


def main(argv=None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    only = None
    if argv and argv[0] == "--only":
        only = argv[1].split(",")
    probs = PLANMOD.check_plan()
    if probs:
        raise SystemExit("文件计划未通过核对：\n" + "\n".join(probs))
    _reset(ROOT)
    c = Corpus(ROOT)
    import importlib
    for name in MODULES:
        if only and name not in only:
            continue
        mod = importlib.import_module("government." + name)
        n0 = len(c.done)
        mod.run(c)
        print("%-10s %3d 个文件" % (name, len(c.done) - n0), flush=True)
    errors = []
    if not only:
        missing = [p.path for p in PLANMOD.PLAN if p.path not in c.done]
        if missing:
            errors.append("计划中未生成的文件：\n  " + "\n  ".join(missing))
    # 口令复用：按真实复用补标，并与计划比对
    c.m.mark_password_reuse()
    plan = {p.path: p for p in PLANMOD.PLAN}
    for e in c.m.files:
        want = "password_reuse" in plan[e["path"]].risks
        got = "password_reuse" in e["risks"]
        if want != got:
            errors.append("口令复用与计划不符：%s（计划 %s，实际 %s）" % (e["path"], want, got))
    # 汇总核对
    files = c.m.files
    n_pl = sum(len(e["planted"]) for e in files)
    types = Counter(p["type"] for e in files for p in e["planted"])
    if not only:
        if n_pl < 500:
            errors.append("埋设值只有 %d 个（下限 500）" % n_pl)
        for t in ("ip", "domain", "url", "email", "phone", "id_card", "bank_card", "uscc", "account", "credential",
                  "private_key", "access_key", "connection_string", "password_hash", "certificate", "mac", "cidr",
                  "host", "business_system", "person", "organization", "department"):
            if types.get(t, 0) < 3:
                errors.append("实体类型 %s 只有 %d 个（下限 3）" % (t, types.get(t, 0)))
        risk_files = Counter(r for e in files for r in e["risks"])
        for r in PLANMOD.RISKS:
            if risk_files.get(r, 0) < 4:
                errors.append("风险 %s 只有 %d 个文件" % (r, risk_files.get(r, 0)))
        for g in ("share_db", "vpn_ops", "cloud_root", "init_pwd"):
            v = PF.CRED[g]
            fmts = {e["format"] for e in files if any(p["value"] == v for p in e["planted"])}
            if len(fmts) < 3:
                errors.append("复用组 %s（%s）只出现在 %d 种格式：%s" % (g, v, len(fmts), sorted(fmts)))
        enc = _encoding_stats(ROOT, files)
        for k, n in (("GBK/GB18030", 3), ("UTF-16", 2), ("CRLF", 3)):
            if len(enc.get(k, [])) < n:
                errors.append("编码 %s 只有 %d 个文件" % (k, len(enc.get(k, []))))
    c.m.gaps_from_matrix()
    c.m.write()
    total = sum(f.stat().st_size for f in ROOT.rglob("*") if f.is_file())
    big = [str(f.relative_to(ROOT)) for f in ROOT.rglob("*") if f.is_file() and f.stat().st_size > 2 * 1024 * 1024]
    if big:
        errors.append("超过 2 MB 的文件：%s" % big)
    if total > 15 * 1024 * 1024:
        errors.append("目录合计 %.1f MB 超过 15 MB" % (total / 1048576))
    print("文件 %d 个，埋设值 %d 个，%d 种实体类型，体积 %.2f MB" % (len(files), n_pl, len(types), total / 1048576))
    if errors:
        print("\n".join("[错误] " + x for x in errors), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
