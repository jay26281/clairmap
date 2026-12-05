"""finance-bank 行业测试数据生成脚本：澜川商业银行股份有限公司（虚构）。

运行：python testdata/generators/finance-bank.py（任何当前目录均可）。
流程：核对文件计划 → 清空并重建 testdata/corpus/finance-bank/ → 按计划逐个生成并 check=True 登记 →
补口令复用 / gaps → 写 manifest → 按 testdata/generators/README.md 第 2、3 节做生成后自检（不满足即退出码非 0）。
代码拆在 testdata/generators/finance-bank/ 下：lcb_profile（单位画像）、lcb_plan（文件计划）、lcb_core（框架）
与各类生成模块。只用标准库与 fmtkit；确定性：一个文件一个种子 random.Random("finance-bank/<相对路径>")。
"""
from __future__ import annotations

import os
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True                      # 不在仓库里留下 __pycache__
HERE = Path(__file__).resolve().parent
TOOLS = HERE.parent / "tools"
OUT = HERE.parent / "corpus" / "finance-bank"
sys.path.insert(0, str(TOOLS))
sys.path.insert(0, str(HERE / "finance-bank"))
# fmtkit 的慢操作缓存（bcrypt / Argon2）放系统临时目录，不写进 testdata/tools
os.environ.setdefault("FMTKIT_CACHE", str(Path(tempfile.gettempdir()) / "fmtkit-cache-finance-bank"))

import shutil  # noqa: E402
import json  # noqa: E402

from fmtkit.manifest import Manifest  # noqa: E402

import lcb_core  # noqa: E402
import lcb_plan  # noqa: E402

MODULES = ["lcb_text", "lcb_conf", "lcb_office", "lcb_sheets", "lcb_legacy", "lcb_slides", "lcb_pdfimg", "lcb_mail",
           "lcb_archive", "lcb_keys", "lcb_ops", "lcb_dev", "lcb_code", "lcb_code2", "lcb_logs"]


def _clean_out() -> None:
    norm = OUT.as_posix().rstrip("/")
    if not norm.endswith("testdata/corpus/finance-bank"):
        raise SystemExit("拒绝清空 %s：路径不以 testdata/corpus/finance-bank 结尾" % OUT)
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)


def main() -> int:
    try:
        sys.stdout.reconfigure(encoding="utf-8")
    except Exception:  # noqa: BLE001
        pass
    probs = lcb_plan.check_plan()
    if probs:
        print("文件计划不满足要求：")
        for p in probs:
            print("  -", p)
        return 1
    _clean_out()
    import importlib
    partial = "--partial" in sys.argv[1:]          # 开发期：只生成已写好的模块（最终验收不得使用）
    for name in MODULES:
        try:
            importlib.import_module(name)
        except ModuleNotFoundError as ex:
            if not partial or ex.name != name:
                raise
    m = Manifest("finance-bank", root=OUT)
    stats = lcb_core.run_all(m, lcb_plan.PLAN, partial)
    m.mark_password_reuse()
    m.gaps_from_matrix()
    m.write()
    if partial:
        for k, v in stats.items():
            if "body_chars" in v:
                print("  正文字数 %5d  %s" % (v["body_chars"], k))
        print("partial：已生成 %d 个文件" % len(stats))
        return 0
    import lcb_selfcheck
    rep = lcb_selfcheck.check(json.loads((OUT / "manifest.json").read_text(encoding="utf-8")), OUT, stats)
    print(rep["text"])
    return 0 if rep["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
